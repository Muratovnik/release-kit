//! The private owner policy and its checks when it loads.
//!
//! The policy lives outside the public checkout, in a private root an owner names in
//! `RELKIT_PRIVATE_ROOT` or in this checkout's local Git setting
//! `releasekit.privateRoot`; `--owner` also finds the sibling `<checkout>-private`.
//! Its location and contents never reach public output: an error names the file and
//! the pattern, never a value or an expression.

use std::ffi::OsString;
use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use regex::Regex;
use toml::Value;

use crate::config::{self, CONFIG_NAME, Config, ConfigError, parse_toml, read_utf8};
use crate::fault::Fault;
use crate::git;
use crate::process::Cancel;
use crate::rules;
use crate::text::pystr;
use crate::text::unicode::casefold;

/// The variable that names the private root for one process; it wins over the
/// checkout's local setting. A relative value resolves from the checkout's parent.
pub const PRIVATE_ROOT_ENV: &str = "RELKIT_PRIVATE_ROOT";
/// The checkout's local Git setting that names the private root; a relative value
/// resolves from the checkout.
pub const PRIVATE_ROOT_CONFIG: &str = "releasekit.privateRoot";
/// Exact private values, one per line; `#` starts a comment line.
pub const PRIVATE_VALUES_FILE: &str = ".publication-private-values";
/// Owner workflows and private patterns, as TOML.
pub const SEMANTIC_POLICY_FILE: &str = ".publication-owner.toml";

/// Variables that would point Git at another repository than the checkout.
pub(crate) const GIT_LOCATION_OVERRIDES: &[&str] = &[
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_DIR",
    "GIT_INDEX_FILE",
    "GIT_NAMESPACE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_WORK_TREE",
];

/// How long reading the local setting may take.
const GIT_CONFIG_TIMEOUT: Duration = Duration::from_secs(30);

/// The owner policy a command needs is unavailable or invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerPolicyError(String);

impl OwnerPolicyError {
    fn new(message: impl Into<String>) -> OwnerPolicyError {
        OwnerPolicyError(message.into())
    }
}

impl fmt::Display for OwnerPolicyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for OwnerPolicyError {}

type Result<T> = std::result::Result<T, OwnerPolicyError>;

/// The private root a command applies, and its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerPolicy {
    /// The resolved private root.
    pub root: PathBuf,
    pub values_path: PathBuf,
    pub semantic_path: PathBuf,
}

/// The kind of finding an owner pattern reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternKind {
    OwnerWorkflow,
    PersonalData,
    MachineObservation,
}

impl PatternKind {
    /// The finding kind, as findings and the policy file spell it.
    pub fn as_str(self) -> &'static str {
        match self {
            PatternKind::OwnerWorkflow => "owner-workflow",
            PatternKind::PersonalData => "personal-data",
            PatternKind::MachineObservation => "machine-observation",
        }
    }

    fn parse(text: &str) -> Option<PatternKind> {
        [
            PatternKind::OwnerWorkflow,
            PatternKind::PersonalData,
            PatternKind::MachineObservation,
        ]
        .into_iter()
        .find(|kind| kind.as_str() == text)
    }
}

/// One `[[patterns]]` entry: a private expression whose matches are findings.
#[derive(Debug, Clone)]
pub struct OwnerPattern {
    /// The name a finding and an error use instead of the expression.
    pub name: String,
    pub kind: PatternKind,
    /// The expression as written. Private: never print it.
    pub expression: String,
    /// The expression compiled with the owner pattern syntax, without flags.
    pub regex: Regex,
}

/// What the loaded owner policy asks the audit to find. Never empty.
#[derive(Debug, Clone, Default)]
pub struct OwnerRules {
    /// Exact private values, stripped, in file order. The rules normalise them when
    /// they match; loading does not.
    pub private_values: Vec<String>,
    /// Names of the owner's own workflows, stripped and without repeats, in file
    /// order; each is a finding wherever it appears.
    pub owner_workflows: Vec<String>,
    pub patterns: Vec<OwnerPattern>,
}

impl OwnerRules {
    fn is_empty(&self) -> bool {
        self.private_values.is_empty()
            && self.owner_workflows.is_empty()
            && self.patterns.is_empty()
    }

    /// The patterns in the form the text and path rules search with.
    pub fn private_patterns(&self) -> Vec<rules::PrivatePattern> {
        self.patterns
            .iter()
            .map(|pattern| rules::PrivatePattern {
                name: pattern.name.clone(),
                kind: pattern.kind.as_str().to_owned(),
                regex: pattern.regex.clone(),
            })
            .collect()
    }
}

impl OwnerPolicy {
    fn at(root: PathBuf) -> OwnerPolicy {
        OwnerPolicy {
            values_path: root.join(PRIVATE_VALUES_FILE),
            semantic_path: root.join(SEMANTIC_POLICY_FILE),
            root,
        }
    }

    /// Read and check both policy files. A missing file contributes nothing, one that is
    /// not a regular file is refused, and a policy with nothing to apply is refused, as
    /// no owner pass may come from it.
    pub fn load(&self) -> Result<OwnerRules> {
        let mut rules = OwnerRules::default();
        if present(
            &self.values_path,
            "owner private-value policy is unavailable",
        )? {
            let text = read_text(&self.values_path).map_err(|error| {
                OwnerPolicyError::new(format!(
                    "owner private-value policy is unavailable: {} ({error})",
                    self.values_path.display()
                ))
            })?;
            rules.private_values = pystr::splitlines(&text)
                .into_iter()
                .map(pystr::strip)
                .filter(|value| !value.is_empty() && !value.starts_with('#'))
                .map(str::to_owned)
                .collect();
        }
        if present(
            &self.semantic_path,
            "owner semantic policy could not be read",
        )? {
            let unreadable = |error: String| {
                OwnerPolicyError::new(format!(
                    "owner semantic policy could not be read: {} ({error})",
                    self.semantic_path.display()
                ))
            };
            let text = read_text(&self.semantic_path).map_err(unreadable)?;
            let raw = parse_toml(&text).map_err(unreadable)?;
            semantic(&raw, &mut rules)?;
        }
        if rules.is_empty() {
            return Err(OwnerPolicyError::new(
                "owner policy is empty; add private values or a semantic owner policy",
            ));
        }
        Ok(rules)
    }
}

/// Whether a policy file is there to read. A directory or a broken symbolic link under
/// the name is a policy that cannot be read, refused with `refusal`, not an empty one.
fn present(path: &Path, refusal: &str) -> Result<bool> {
    if path.is_file() {
        return Ok(true);
    }
    if std::fs::symlink_metadata(path).is_ok() {
        return Err(OwnerPolicyError::new(format!(
            "{refusal}: {} (not a regular file)",
            path.display()
        )));
    }
    Ok(false)
}

/// Read a policy file as text; an unreadable or undecodable file is an error, not an
/// absent one.
fn read_text(path: &Path) -> std::result::Result<String, String> {
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    read_utf8(&bytes)
}

fn semantic(raw: &toml::Table, rules: &mut OwnerRules) -> Result<()> {
    let mut unknown: Vec<&str> = raw
        .keys()
        .map(String::as_str)
        .filter(|key| !["version", "owner_workflows", "patterns"].contains(key))
        .collect();
    if !unknown.is_empty() {
        unknown.sort_unstable();
        return Err(OwnerPolicyError::new(format!(
            "unknown owner semantic policy key(s): {}",
            unknown.join(", ")
        )));
    }
    // The reference compares with `!= 1`, which 1.0 and true also pass.
    let version_one = match raw.get("version") {
        None => true,
        Some(Value::Integer(number)) => *number == 1,
        Some(Value::Float(number)) => *number == 1.0,
        Some(Value::Boolean(flag)) => *flag,
        Some(_) => false,
    };
    if !version_one {
        return Err(OwnerPolicyError::new(
            "owner semantic policy version must be 1",
        ));
    }

    let workflows: Option<Vec<&str>> = match raw.get("owner_workflows") {
        None => Some(Vec::new()),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .filter(|text| !pystr::strip(text).is_empty() && !text.contains(['\n', '\r']))
            })
            .collect(),
        Some(_) => None,
    };
    let workflows = workflows.ok_or_else(|| {
        OwnerPolicyError::new("owner_workflows must be a list of non-empty strings")
    })?;
    for workflow in workflows {
        let workflow = pystr::strip(workflow);
        if !rules.owner_workflows.iter().any(|seen| seen == workflow) {
            rules.owner_workflows.push(workflow.to_owned());
        }
    }

    let items: &[Value] = match raw.get("patterns") {
        None => &[],
        Some(Value::Array(items)) => items,
        Some(_) => return Err(OwnerPolicyError::new("patterns must be an array of tables")),
    };
    for item in items {
        rules.patterns.push(pattern(item, &rules.patterns)?);
    }
    Ok(())
}

fn pattern(item: &Value, seen: &[OwnerPattern]) -> Result<OwnerPattern> {
    let fields = item.as_table().filter(|table| {
        table.len() == 3
            && ["name", "kind", "expression"]
                .iter()
                .all(|key| table.contains_key(*key))
    });
    let Some(fields) = fields else {
        return Err(OwnerPolicyError::new(
            "each owner pattern must contain name, kind, and expression",
        ));
    };
    let text = |key: &str| fields.get(key).and_then(Value::as_str).unwrap_or_default();
    if fields.values().any(|value| {
        value
            .as_str()
            .is_none_or(|text| pystr::strip(text).is_empty())
    }) {
        return Err(OwnerPolicyError::new(
            "owner pattern fields must be non-empty strings",
        ));
    }
    let (name, kind, expression) = (text("name"), text("kind"), text("expression"));
    if name.contains(['\n', '\r']) || kind.contains(['\n', '\r']) {
        return Err(OwnerPolicyError::new(
            "owner pattern name and kind must be single-line",
        ));
    }
    if seen.iter().any(|pattern| pattern.name == name) {
        return Err(OwnerPolicyError::new(format!(
            "duplicate owner pattern name: {name}"
        )));
    }
    let Some(kind) = PatternKind::parse(kind) else {
        return Err(OwnerPolicyError::new(format!(
            "owner pattern {name} kind must be one of: machine-observation, owner-workflow, \
             personal-data"
        )));
    };
    let regex = config::compile_expression(expression, false).map_err(|error| {
        OwnerPolicyError::new(format!("owner pattern {name} is invalid: {error}"))
    })?;
    Ok(OwnerPattern {
        name: name.to_owned(),
        kind,
        expression: expression.to_owned(),
        regex,
    })
}

/// The owner policy a command applies: always when `required`, otherwise only when
/// the process or this checkout names a private root. A named root that is missing
/// fails closed. The sibling `<checkout>-private` is a guess, so on its own it never
/// turns the policy on; a required policy still finds it.
pub fn select(public_root: &Path, required: bool) -> Result<Option<OwnerPolicy>> {
    select_with(public_root, required, std::env::var_os(PRIVATE_ROOT_ENV))
}

/// The owner policy found by the process override, the local setting or the sibling
/// convention, in that order.
pub fn discover(public_root: &Path) -> Result<OwnerPolicy> {
    let (override_root, configured) = selection(public_root, std::env::var_os(PRIVATE_ROOT_ENV))?;
    resolve_policy(public_root, override_root, configured)
}

fn select_with(
    public_root: &Path,
    required: bool,
    environment: Option<OsString>,
) -> Result<Option<OwnerPolicy>> {
    let (override_root, configured) = selection(public_root, environment)?;
    if !(required || override_root.is_some() || configured.is_some()) {
        return Ok(None);
    }
    resolve_policy(public_root, override_root, configured).map(Some)
}

/// The process override and, only without one, this checkout's local setting.
fn selection(
    public_root: &Path,
    environment: Option<OsString>,
) -> Result<(Option<PathBuf>, Option<String>)> {
    let override_root = environment_override(environment);
    let configured = match override_root {
        Some(_) => None,
        None => configured_private_root(public_root)?,
    };
    Ok((override_root, configured))
}

/// The override's value stripped as the reference strips it; empty is no override.
fn environment_override(value: Option<OsString>) -> Option<PathBuf> {
    let value = value?;
    match value.to_str() {
        Some(text) => {
            let text = pystr::strip(text);
            (!text.is_empty()).then(|| PathBuf::from(text))
        }
        None => Some(PathBuf::from(value)),
    }
}

fn resolve_policy(
    public_root: &Path,
    override_root: Option<PathBuf>,
    configured: Option<String>,
) -> Result<OwnerPolicy> {
    let (private_root, selected_by) = if let Some(candidate) = override_root {
        let candidate = expand_user(&candidate);
        let base = public_root.parent().unwrap_or(public_root);
        (resolve(&base.join(candidate)), PRIVATE_ROOT_ENV.to_owned())
    } else if let Some(candidate) = configured {
        let candidate = expand_user(Path::new(&candidate));
        (
            resolve(&public_root.join(candidate)),
            format!("repository-local {PRIVATE_ROOT_CONFIG}"),
        )
    } else {
        let mut sibling = public_root.file_name().unwrap_or_default().to_os_string();
        sibling.push("-private");
        let base = public_root.parent().unwrap_or(public_root);
        (
            resolve(&base.join(sibling)),
            "the sibling convention".to_owned(),
        )
    };
    if !private_root.is_dir() {
        return Err(OwnerPolicyError::new(format!(
            "private owner root selected by {selected_by} is unavailable: {}",
            private_root.display()
        )));
    }
    Ok(OwnerPolicy::at(private_root))
}

/// `~` and `~/...` with the user's home directory, as Python's `expanduser` reads it
/// from the environment. `~user` is left as written.
fn expand_user(path: &Path) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    let rest = match text.strip_prefix('~') {
        Some(rest)
            if rest.is_empty()
                || rest.starts_with('/')
                || (cfg!(windows) && rest.starts_with('\\')) =>
        {
            rest
        }
        _ => return path.to_path_buf(),
    };
    let home = if cfg!(windows) {
        std::env::var_os("USERPROFILE").or_else(|| {
            let mut home = std::env::var_os("HOMEDRIVE")?;
            home.push(std::env::var_os("HOMEPATH")?);
            Some(home)
        })
    } else {
        std::env::var_os("HOME")
    };
    match home {
        Some(home) => PathBuf::from(home).join(rest.trim_start_matches(['/', '\\'])),
        None => path.to_path_buf(),
    }
}

/// `path` made absolute and resolved as Python's `Path.resolve()` does when the path
/// may not exist: component by component, so a link is resolved before a `..` after it
/// climbs out of its target; a part that does not exist is kept as written.
pub fn resolve(path: &Path) -> PathBuf {
    let absolute = match std::env::current_dir() {
        Ok(directory) => directory.join(path),
        Err(_) => path.to_path_buf(),
    };
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            Component::Normal(part) => {
                resolved.push(part);
                if let Ok(target) = dunce::canonicalize(&resolved) {
                    resolved = target;
                }
            }
            // A drive or the root names no link of its own.
            other => resolved.push(other),
        }
    }
    resolved
}

/// The one value of this checkout's local `releasekit.privateRoot`, read without
/// includes and with Git pointed at the checkout, or `None` when it is unset.
fn configured_private_root(public_root: &Path) -> Result<Option<String>> {
    if std::fs::symlink_metadata(public_root.join(".git")).is_err() {
        return Ok(None);
    }
    let unreadable =
        || OwnerPolicyError::new("repository-local owner policy configuration could not be read");
    let (code, stdout) = git_config_values(public_root).map_err(|_| unreadable())?;
    match code {
        0 => {}
        1 => return Ok(None),
        _ => return Err(unreadable()),
    }
    let stdout = String::from_utf8(stdout).map_err(|_| unreadable())?;
    configured_value(&stdout).map(Some)
}

/// The value in `git config --null --get-all` output that names one private root.
fn configured_value(stdout: &str) -> Result<String> {
    let Some(values) = stdout.strip_suffix('\0') else {
        return Err(OwnerPolicyError::new(
            "repository-local owner policy configuration returned malformed data",
        ));
    };
    let values: Vec<&str> = values.split('\0').collect();
    let [value] = values[..] else {
        return Err(several_values());
    };
    let value = pystr::strip(value);
    if value.is_empty() {
        return Err(several_values());
    }
    if value.contains(['\n', '\r']) {
        return Err(OwnerPolicyError::new(format!(
            "repository-local {PRIVATE_ROOT_CONFIG} must be a single-line path"
        )));
    }
    Ok(value.to_owned())
}

fn several_values() -> OwnerPolicyError {
    OwnerPolicyError::new(format!(
        "repository-local {PRIVATE_ROOT_CONFIG} must have exactly one non-empty value"
    ))
}

/// Run `git config --local --no-includes --null --get-all releasekit.privateRoot` in
/// `root` with a deadline, with Git pointed at the checkout: its exit code and standard
/// output. A run that did not end is an error; the caller words it.
fn git_config_values(root: &Path) -> std::result::Result<(i64, Vec<u8>), Fault> {
    let mut command = git::command(
        root,
        &[
            "config",
            "--local",
            "--no-includes",
            "--null",
            "--get-all",
            PRIVATE_ROOT_CONFIG,
        ],
    );
    for name in GIT_LOCATION_OVERRIDES {
        command.env_remove(name);
    }
    let output = git::run_bounded(command, None, GIT_CONFIG_TIMEOUT, &Cancel::new(), |_| {
        String::new()
    })?;
    Ok((output.code, output.stdout))
}

/// Both policies an audit applies, loaded and checked against each other.
#[derive(Debug, Clone)]
pub struct Policy {
    /// The repository's relkit.toml; `config.root` is the resolved repository root.
    pub config: Config,
    /// The private root applied, when one is.
    pub owner: Option<OwnerPolicy>,
    /// The owner's rules; empty when no owner policy applies.
    pub rules: OwnerRules,
}

/// Why the policies could not be loaded. The message is safe to print.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyError {
    Config(ConfigError),
    Owner(OwnerPolicyError),
}

impl fmt::Display for PolicyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PolicyError::Config(error) => fmt::Display::fmt(error, formatter),
            PolicyError::Owner(error) => fmt::Display::fmt(error, formatter),
        }
    }
}

impl std::error::Error for PolicyError {}

/// Load the repository policy of `root` from the worktree and the owner policy that
/// applies to it, required when `owner_required`. A product provider that is also an
/// owner workflow is a contradiction and refused.
pub fn load_policy(root: &Path, owner_required: bool) -> std::result::Result<Policy, PolicyError> {
    policy_with(root, owner_required, config::load)
}

/// [`load_policy`] with relkit.toml read from the Git index, as the index audit reads it.
pub fn load_index_policy(
    root: &Path,
    owner_required: bool,
) -> std::result::Result<Policy, PolicyError> {
    policy_with(root, owner_required, config::load_index)
}

fn policy_with(
    root: &Path,
    owner_required: bool,
    load: fn(&Path) -> std::result::Result<Config, ConfigError>,
) -> std::result::Result<Policy, PolicyError> {
    let root = resolve(root);
    let config = load(&root).map_err(PolicyError::Config)?;
    let owner = select(&root, owner_required).map_err(PolicyError::Owner)?;
    let rules = match &owner {
        Some(policy) => policy.load().map_err(PolicyError::Owner)?,
        None => OwnerRules::default(),
    };
    provider_overlap(&config, &rules).map_err(PolicyError::Owner)?;
    Ok(Policy {
        config,
        owner,
        rules,
    })
}

fn provider_overlap(config: &Config, rules: &OwnerRules) -> Result<()> {
    let workflows: Vec<_> = rules
        .owner_workflows
        .iter()
        .map(|name| casefold(name))
        .collect();
    let mut overlap: Vec<&str> = config
        .exposure
        .providers
        .iter()
        .map(|provider| provider.name.as_str())
        .filter(|name| workflows.contains(&casefold(name)))
        .collect();
    if overlap.is_empty() {
        return Ok(());
    }
    overlap.sort_unstable();
    Err(OwnerPolicyError::new(format!(
        "product provider is also declared as owner workflow: {}; remove it from \
         [exposure.providers] in {} or from the owner policy's workflows",
        overlap.join(", "),
        config.root.join(CONFIG_NAME).display()
    )))
}

#[cfg(test)]
mod tests;
