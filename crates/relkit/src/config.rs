//! The repository's relkit.toml and the release and changelog settings it declares.
//!
//! Every audit loads the whole file, `[release]` and `[changelog]` included, so a
//! table a later command would refuse is refused on the command a project runs daily.
//! The file is public: it names no private location and no forbidden name.
//!
//! Keys no adopter set are withdrawn. A withdrawn key is refused by name rather than
//! ignored, so an adopter never trusts a setting that does nothing.

use std::borrow::Cow;
use std::fmt;
use std::path::{Path, PathBuf};

use regex::{Regex, RegexBuilder};
use toml::{Table, Value};

mod release;

pub use release::{Publisher, Release};

/// The repository policy's file name, at the repository root.
pub const CONFIG_NAME: &str = "relkit.toml";

const TOP_LEVEL_KEYS: &[&str] = &["exposure", "changelog", "release"];

const EXPOSURE_KEYS: &[&str] = &[
    "baseline",
    "exclude",
    "private_paths",
    "private_files",
    "private_suffixes",
    "required_ignores",
    "allowed_users",
    "betterleaks_config",
    "owner_identities",
    "hosted_ci",
    "forbid_png_metadata",
    "forbid_ai_attribution",
    "forbid_internal_planning",
    "forbid_machine_observations",
    "providers",
    "provenance_required",
    "provenance",
];

/// `[exposure]` keys earlier releases read and this one refuses by name.
const WITHDRAWN_EXPOSURE_KEYS: &[&str] = &[
    "forbidden_suffixes",
    "allowed_identities",
    "include_candidates",
    "inspect_archives",
    "check_secrets",
    "check_links",
];

const CHANGELOG_KEYS: &[&str] = &["profile", "first_version", "generator", "units"];
const WITHDRAWN_CHANGELOG_KEYS: &[&str] = &["section_aliases"];
const GENERATOR_KEYS: &[&str] = &["engine"];
const WITHDRAWN_GENERATOR_KEYS: &[&str] = &["command"];

/// The repository policy is missing or invalid. The message names the key or file at
/// fault and is safe to print: relkit.toml is public.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(String);

impl ConfigError {
    fn new(message: impl Into<String>) -> ConfigError {
        ConfigError(message.into())
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for ConfigError {}

type Result<T> = std::result::Result<T, ConfigError>;

/// The loaded relkit.toml of one repository.
#[derive(Debug, Clone)]
pub struct Config {
    /// The repository root the file was read from, as the caller gave it;
    /// `owner::load_policy` resolves it first.
    pub root: PathBuf,
    /// The publication rules the audit applies.
    pub exposure: Exposure,
    /// How release notes are validated and drafted; the audit only validates it.
    pub changelog: Changelog,
    /// The release contract, when the project declares one; the audit only
    /// validates it.
    pub release: Option<Release>,
}

/// `[exposure]`: what the audit judges and how.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exposure {
    /// Recorded findings: a normalised repository path and the finding kinds accepted
    /// there, in file order. Debt that has to shrink, not an exclusion.
    pub baseline: Vec<(String, Vec<String>)>,
    /// Path globs the content rules do not apply to: a fixture that has to contain
    /// what a rule detects.
    pub exclude: Vec<String>,
    /// Directories that must never be tracked, whatever they contain.
    pub private_paths: Vec<String>,
    /// Files that must never be tracked.
    pub private_files: Vec<String>,
    /// File suffixes, each beginning with `.`, that must never be tracked.
    pub private_suffixes: Vec<String>,
    /// Paths the repository must ignore.
    pub required_ignores: Vec<String>,
    /// User names a home-directory path may name without a finding.
    pub allowed_users: Vec<String>,
    /// The Betterleaks configuration, repository-relative.
    pub betterleaks_config: String,
    /// The owners' Git identities (`Name <email>`), scoping `forbid_ai_attribution`
    /// in history to their commits.
    pub owner_identities: Vec<String>,
    /// How hosted CI must treat a private repository, when declared.
    pub hosted_ci: Option<HostedCi>,
    /// Whether a PNG carrying text or EXIF metadata chunks is a finding.
    pub forbid_png_metadata: bool,
    /// Whether attribution to an AI or coding agent is a finding.
    pub forbid_ai_attribution: bool,
    /// Whether references to internal planning, such as card numbers, are a finding.
    pub forbid_internal_planning: bool,
    /// Whether observations of the workstation an agent ran on are a finding.
    pub forbid_machine_observations: bool,
    /// Named providers, public vocabulary only on their declared surfaces; file order.
    pub providers: Vec<Provider>,
    /// Path globs whose files must declare their provenance.
    pub provenance_required: Vec<String>,
    /// Declared provenance by normalised path glob, in file order.
    pub provenance: Vec<(String, ProvenanceKind)>,
}

impl Default for Exposure {
    fn default() -> Exposure {
        Exposure {
            baseline: Vec::new(),
            exclude: Vec::new(),
            private_paths: Vec::new(),
            private_files: Vec::new(),
            private_suffixes: Vec::new(),
            required_ignores: Vec::new(),
            allowed_users: Vec::new(),
            betterleaks_config: ".betterleaks.toml".into(),
            owner_identities: Vec::new(),
            hosted_ci: None,
            forbid_png_metadata: false,
            forbid_ai_attribution: false,
            forbid_internal_planning: false,
            forbid_machine_observations: false,
            providers: Vec::new(),
            provenance_required: Vec::new(),
            provenance: Vec::new(),
        }
    }
}

/// `hosted_ci`: `public-only` declares that hosted jobs do not run while the
/// repository is private, and the audit requires every workflow job to skip itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostedCi {
    PublicOnly,
}

/// One `[exposure.providers.<name>]` table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provider {
    pub name: String,
    pub role: ProviderRole,
    /// Normalised path globs where the name may appear.
    pub allowed_surfaces: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderRole {
    ProductDataProvider,
}

/// The origin `[exposure.provenance]` declares for test data and screenshots:
/// synthetic and anonymised material passes, machine-derived material is a finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvenanceKind {
    Synthetic,
    Anonymized,
    MachineDerived,
}

/// `[changelog]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changelog {
    /// The layout release notes follow; `None` when the project declares none, which
    /// a command that validates notes refuses.
    pub profile: Option<ChangelogProfile>,
    /// The first version the changelog covers, as written (a `v` prefix allowed).
    pub first_version: Option<String>,
    /// The provisioned tool that drafts an entry, when declared.
    pub generator: Option<GeneratorEngine>,
    /// What one line of a draft stands for.
    pub units: ChangelogUnits,
}

impl Default for Changelog {
    fn default() -> Changelog {
        Changelog {
            profile: None,
            first_version: None,
            generator: None,
            units: ChangelogUnits::Commits,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangelogProfile {
    Strict,
    ConventionalChangelog,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeneratorEngine {
    GitCliff,
}

/// Every releasable commit, or each commit on the first-parent line of `HEAD`, where
/// a merge stands for its whole branch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangelogUnits {
    Commits,
    FirstParent,
}

/// Read and validate `root`'s relkit.toml from the worktree. `root` is used as given;
/// the caller resolves it.
pub fn load(root: &Path) -> Result<Config> {
    let path = root.join(CONFIG_NAME);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(ConfigError::new(format!(
                "{CONFIG_NAME} is missing from {}",
                root.display()
            )));
        }
        Err(error) => {
            return Err(ConfigError::new(format!(
                "{CONFIG_NAME} could not be read: {error}"
            )));
        }
    };
    let text = decode_text(&bytes)
        .map_err(|error| ConfigError::new(format!("{CONFIG_NAME} could not be read: {error}")))?;
    parse(root, &text)
}

/// Validate the text of a relkit.toml read from `root`, from the worktree or the index.
pub fn parse(root: &Path, text: &str) -> Result<Config> {
    let raw = parse_toml(text)
        .map_err(|error| ConfigError::new(format!("{CONFIG_NAME} could not be read: {error}")))?;
    unknown_keys(&raw, TOP_LEVEL_KEYS, &[], "unknown top-level key(s)")?;
    let empty = Table::new();
    let section = match raw.get("exposure") {
        None => &empty,
        Some(Value::Table(table)) => table,
        Some(_) => return Err(ConfigError::new("[exposure] must be a table")),
    };
    unknown_keys(
        section,
        EXPOSURE_KEYS,
        WITHDRAWN_EXPOSURE_KEYS,
        "unknown [exposure] key(s)",
    )?;
    withdrawn_keys(section, WITHDRAWN_EXPOSURE_KEYS, "[exposure]")?;

    // The order of the checks is the reference's, so the first error reported agrees.
    let order = |table: &str| file_order(text, &["exposure", table]);
    let baseline = baseline(section, &order("baseline"))?;
    let private_paths = portable_list(section, "private_paths", false)?;
    let private_files = portable_list(section, "private_files", false)?;
    let required_ignores = portable_list(section, "required_ignores", false)?;
    let private_suffixes = strings(section, "private_suffixes")?;
    if private_suffixes.iter().any(|value| {
        value.is_empty()
            || py_strip(value) != value
            || !value.starts_with('.')
            || value.contains(['/', '\\'])
            || value.contains(['*', '?', '['])
    }) {
        return Err(ConfigError::new(
            "private_suffixes entries must be non-empty file suffixes beginning with '.'",
        ));
    }
    let betterleaks_config = portable_repository_path(
        &string(section, "betterleaks_config", ".betterleaks.toml")?,
        "betterleaks_config",
        false,
    )?;
    let owner_identities = strings(section, "owner_identities")?;
    if !owner_identities.is_empty() && !boolean(section, "forbid_ai_attribution", false)? {
        return Err(ConfigError::new(
            "owner_identities scopes forbid_ai_attribution and has no effect without it",
        ));
    }
    let hosted_ci = match section.get("hosted_ci") {
        None => None,
        Some(_) => match string(section, "hosted_ci", "")?.as_str() {
            "public-only" => Some(HostedCi::PublicOnly),
            _ => return Err(ConfigError::new("hosted_ci must be one of: public-only")),
        },
    };
    let release = raw.get("release").map(release::release).transpose()?;
    let changelog = changelog(&raw)?;
    let exposure = Exposure {
        baseline,
        exclude: portable_list(section, "exclude", true)?,
        private_paths,
        private_files,
        private_suffixes,
        required_ignores,
        allowed_users: strings(section, "allowed_users")?,
        betterleaks_config,
        owner_identities,
        hosted_ci,
        forbid_png_metadata: boolean(section, "forbid_png_metadata", false)?,
        forbid_ai_attribution: boolean(section, "forbid_ai_attribution", false)?,
        forbid_internal_planning: boolean(section, "forbid_internal_planning", false)?,
        forbid_machine_observations: boolean(section, "forbid_machine_observations", false)?,
        providers: providers(section, &order("providers"))?,
        provenance_required: portable_list(section, "provenance_required", true)?,
        provenance: provenance(section, &order("provenance"))?,
    };
    Ok(Config {
        root: root.to_path_buf(),
        exposure,
        changelog,
        release,
    })
}

/// Refuse keys of `table` that are neither `known` nor `withdrawn`, sorted.
fn unknown_keys(table: &Table, known: &[&str], withdrawn: &[&str], label: &str) -> Result<()> {
    let mut unknown: Vec<&str> = table
        .keys()
        .map(String::as_str)
        .filter(|key| !known.contains(key) && !withdrawn.contains(key))
        .collect();
    if unknown.is_empty() {
        return Ok(());
    }
    unknown.sort_unstable();
    Err(ConfigError::new(format!("{label}: {}", unknown.join(", "))))
}

/// Refuse withdrawn keys of `table` by name, sorted.
fn withdrawn_keys(table: &Table, withdrawn: &[&str], section: &str) -> Result<()> {
    let mut present: Vec<&str> = withdrawn
        .iter()
        .copied()
        .filter(|key| table.contains_key(*key))
        .collect();
    if present.is_empty() {
        return Ok(());
    }
    present.sort_unstable();
    Err(ConfigError::new(format!(
        "withdrawn {section} key(s): {}; this release no longer reads them, remove them from \
         {CONFIG_NAME}",
        present.join(", ")
    )))
}

fn string(section: &Table, key: &str, default: &str) -> Result<String> {
    match section.get(key) {
        None => Ok(default.to_owned()),
        Some(Value::String(value)) => Ok(value.clone()),
        Some(_) => Err(ConfigError::new(format!("{key} must be a string"))),
    }
}

fn strings(section: &Table, key: &str) -> Result<Vec<String>> {
    match section.get(key) {
        None => Ok(Vec::new()),
        Some(value) => string_list(value)
            .ok_or_else(|| ConfigError::new(format!("{key} must be a list of strings"))),
    }
}

fn string_list(value: &Value) -> Option<Vec<String>> {
    value
        .as_array()?
        .iter()
        .map(|item| item.as_str().map(str::to_owned))
        .collect()
}

fn boolean(section: &Table, key: &str, default: bool) -> Result<bool> {
    match section.get(key) {
        None => Ok(default),
        Some(Value::Boolean(value)) => Ok(*value),
        Some(_) => Err(ConfigError::new(format!("{key} must be true or false"))),
    }
}

fn portable_list(section: &Table, key: &str, allow_glob: bool) -> Result<Vec<String>> {
    strings(section, key)?
        .iter()
        .map(|value| portable_repository_path(value, key, allow_glob))
        .collect()
}

/// `value` as a portable repository-relative path in its normalised spelling: `.`
/// segments and repeated or trailing slashes dropped. Refuses a path that leaves the
/// repository, one some supported filesystem cannot hold (a drive, `<>"|`, a segment
/// ending in a space or dot, a Windows device name) and, unless `allow_glob`, a glob.
fn portable_repository_path(value: &str, key: &str, allow_glob: bool) -> Result<String> {
    if value.is_empty()
        || py_strip(value) != value
        || value.contains('\\')
        || value
            .chars()
            .any(|character| character < ' ' || character == '\x7f')
    {
        return Err(ConfigError::new(format!(
            "{key} must be a non-empty portable repository-relative path"
        )));
    }
    // As a POSIX path: a leading slash is absolute; empty and `.` segments vanish.
    let parts: Vec<&str> = value
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    if value.starts_with('/') || parts.is_empty() || parts.contains(&"..") {
        return Err(ConfigError::new(format!(
            "{key} must stay inside the guarded repository"
        )));
    }
    if parts.iter().any(|part| {
        part.contains([':', '<', '>', '"', '|'])
            || part.ends_with([' ', '.'])
            || reserved_stem(part)
    }) {
        return Err(ConfigError::new(format!(
            "{key} must be portable across supported filesystems"
        )));
    }
    if !allow_glob && value.contains(['*', '?', '[']) {
        return Err(ConfigError::new(format!(
            "{key} must name an exact repository path, not a glob"
        )));
    }
    Ok(parts.join("/"))
}

/// Whether one path segment names a Windows device, with or without a suffix.
fn reserved_stem(part: &str) -> bool {
    // Full case folding maps no other character onto these ASCII names, so ASCII
    // lowercasing decides the same.
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(stem.as_str(), "aux" | "con" | "nul" | "prn")
        || ["com", "lpt"].iter().any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|digit| matches!(digit.as_bytes(), [b'1'..=b'9']))
        })
}

/// The keys of the table at `path` in `text`, in the order the file writes them. The
/// parsed table keeps its keys sorted; the reference keeps a table in file order, and
/// that order shows in what it reports.
fn file_order(text: &str, path: &[&str]) -> Vec<String> {
    let Ok(document) = toml::de::DeTable::parse(text) else {
        return Vec::new();
    };
    let mut table = document.get_ref();
    for name in path {
        let inner = table
            .iter()
            .find(|(key, _)| key.get_ref() == name)
            .map(|(_, value)| value.get_ref());
        match inner {
            Some(toml::de::DeValue::Table(inner)) => table = inner,
            _ => return Vec::new(),
        }
    }
    let mut keys: Vec<(usize, String)> = table
        .iter()
        .map(|(key, _)| (key.span().start, key.get_ref().to_string()))
        .collect();
    keys.sort_unstable();
    keys.into_iter().map(|(_, key)| key).collect()
}

/// The entries of `table` in `order`; an entry `order` does not name comes last.
fn in_order<'a>(table: &'a Table, order: &[String]) -> Vec<(&'a String, &'a Value)> {
    let mut entries: Vec<(&String, &Value)> = table.iter().collect();
    entries.sort_by_key(|(key, _)| {
        order
            .iter()
            .position(|known| known == *key)
            .unwrap_or(usize::MAX)
    });
    entries
}

fn baseline(section: &Table, order: &[String]) -> Result<Vec<(String, Vec<String>)>> {
    let invalid = || {
        ConfigError::new(
            "[exposure.baseline] must map a string path to a list of string finding kinds",
        )
    };
    let table = match section.get("baseline") {
        None => return Ok(Vec::new()),
        Some(Value::Table(table)) => table,
        Some(_) => return Err(invalid()),
    };
    let entries: Vec<(&String, Vec<String>)> = in_order(table, order)
        .into_iter()
        .map(|(path, kinds)| string_list(kinds).map(|kinds| (path, kinds)))
        .collect::<Option<_>>()
        .ok_or_else(invalid)?;
    let mut answer: Vec<(String, Vec<String>)> = Vec::with_capacity(entries.len());
    for (path, kinds) in entries {
        let path = portable_repository_path(path, "[exposure.baseline] path", false)?;
        answer.push((path, kinds));
    }
    if has_duplicates(answer.iter().map(|(path, _)| path)) {
        return Err(ConfigError::new(
            "[exposure.baseline] paths must be unique after normalization",
        ));
    }
    Ok(answer)
}

fn has_duplicates<'a>(items: impl Iterator<Item = &'a String>) -> bool {
    let mut seen = std::collections::HashSet::new();
    items.into_iter().any(|item| !seen.insert(item))
}

fn providers(section: &Table, order: &[String]) -> Result<Vec<Provider>> {
    let invalid = || ConfigError::new("[exposure.providers] must map provider names to tables");
    let table = match section.get("providers") {
        None => return Ok(Vec::new()),
        Some(Value::Table(table)) => table,
        Some(_) => return Err(ConfigError::new("[exposure.providers] must be a table")),
    };
    let mut answer = Vec::with_capacity(table.len());
    for (name, value) in in_order(table, order) {
        let Value::Table(value) = value else {
            return Err(invalid());
        };
        if py_strip(name).is_empty() || py_strip(name) != name || name.contains(['\n', '\r']) {
            return Err(invalid());
        }
        unknown_keys(
            value,
            &["role", "allowed_surfaces"],
            &[],
            &format!("unknown [exposure.providers.{name}] key(s)"),
        )?;
        let role = match string(value, "role", "")?.as_str() {
            "product-data-provider" => ProviderRole::ProductDataProvider,
            _ => {
                return Err(ConfigError::new(format!(
                    "provider {name} role must be one of: product-data-provider"
                )));
            }
        };
        let surfaces = strings(value, "allowed_surfaces")?;
        if surfaces.is_empty() {
            return Err(ConfigError::new(format!(
                "provider {name} allowed_surfaces must not be empty"
            )));
        }
        let key = format!("provider {name} allowed_surfaces");
        let allowed_surfaces = surfaces
            .iter()
            .map(|surface| portable_repository_path(surface, &key, true))
            .collect::<Result<_>>()?;
        answer.push(Provider {
            name: name.clone(),
            role,
            allowed_surfaces,
        });
    }
    Ok(answer)
}

fn provenance(section: &Table, order: &[String]) -> Result<Vec<(String, ProvenanceKind)>> {
    let invalid = || ConfigError::new("[exposure.provenance] must map path patterns to strings");
    let table = match section.get("provenance") {
        None => return Ok(Vec::new()),
        Some(Value::Table(table)) => table,
        Some(_) => return Err(invalid()),
    };
    if table.values().any(|kind| !kind.is_str()) {
        return Err(invalid());
    }
    let mut answer: Vec<(String, ProvenanceKind)> = Vec::with_capacity(table.len());
    for (pattern, kind) in in_order(table, order) {
        let normalized =
            portable_repository_path(pattern, "[exposure.provenance] path pattern", true)?;
        let kind = match kind.as_str().unwrap_or_default() {
            "synthetic" => ProvenanceKind::Synthetic,
            "anonymized" => ProvenanceKind::Anonymized,
            "machine-derived" => ProvenanceKind::MachineDerived,
            _ => {
                return Err(ConfigError::new(format!(
                    "provenance for {pattern} must be one of: anonymized, machine-derived, synthetic"
                )));
            }
        };
        if answer.iter().any(|(seen, _)| *seen == normalized) {
            return Err(ConfigError::new(
                "[exposure.provenance] paths must be unique after normalization",
            ));
        }
        answer.push((normalized, kind));
    }
    Ok(answer)
}

fn changelog(raw: &Table) -> Result<Changelog> {
    let empty = Table::new();
    let section = match raw.get("changelog") {
        None => &empty,
        Some(Value::Table(table)) => table,
        Some(_) => return Err(ConfigError::new("[changelog] must be a table")),
    };
    unknown_keys(
        section,
        CHANGELOG_KEYS,
        WITHDRAWN_CHANGELOG_KEYS,
        "unknown [changelog] key(s)",
    )?;
    let profile = match section.get("profile") {
        None => None,
        Some(_) => Some(match string(section, "profile", "")?.as_str() {
            "strict" => ChangelogProfile::Strict,
            "conventional-changelog" => ChangelogProfile::ConventionalChangelog,
            "legacy" => {
                return Err(ConfigError::new(
                    "changelog.profile \"legacy\" is withdrawn: this release no longer reads \
                     it; choose conventional-changelog or strict",
                ));
            }
            "vue-like" => {
                return Err(ConfigError::new(
                    "changelog.profile \"vue-like\" is withdrawn: it was the former name of \
                     conventional-changelog; set profile = \"conventional-changelog\"",
                ));
            }
            _ => {
                return Err(ConfigError::new(
                    "changelog.profile must be one of: conventional-changelog, strict",
                ));
            }
        }),
    };
    let first_version = match section.get("first_version") {
        None => None,
        Some(_) => {
            let value = string(section, "first_version", "")?;
            if !is_version(&value) {
                return Err(ConfigError::new(
                    "changelog.first_version must be a SemVer version or tag",
                ));
            }
            Some(value)
        }
    };
    withdrawn_keys(section, WITHDRAWN_CHANGELOG_KEYS, "[changelog]")?;
    let units = match string(section, "units", "commits")?.as_str() {
        "commits" => ChangelogUnits::Commits,
        "first-parent" => ChangelogUnits::FirstParent,
        _ => {
            return Err(ConfigError::new(
                "changelog.units must be one of: commits, first-parent",
            ));
        }
    };
    let generator = match section.get("generator") {
        None => None,
        Some(Value::Table(table)) => Some(generator(table)?),
        Some(_) => return Err(ConfigError::new("[changelog.generator] must be a table")),
    };
    Ok(Changelog {
        profile,
        first_version,
        generator,
        units,
    })
}

fn generator(table: &Table) -> Result<GeneratorEngine> {
    unknown_keys(
        table,
        GENERATOR_KEYS,
        WITHDRAWN_GENERATOR_KEYS,
        "unknown [changelog.generator] key(s)",
    )?;
    withdrawn_keys(table, WITHDRAWN_GENERATOR_KEYS, "[changelog.generator]")?;
    if !table.contains_key("engine") {
        return Err(ConfigError::new(
            "[changelog.generator] needs engine, the provisioned tool that drafts an entry",
        ));
    }
    match string(table, "engine", "")?.as_str() {
        "git-cliff" => Ok(GeneratorEngine::GitCliff),
        _ => Err(ConfigError::new(
            "changelog.generator.engine must be one of: git-cliff",
        )),
    }
}

/// Whether `value`, without a leading `v` before a digit, is a SemVer 2.0.0 version.
fn is_version(value: &str) -> bool {
    let value = match value.as_bytes() {
        [b'v' | b'V', b'0'..=b'9', ..] => &value[1..],
        _ => value,
    };
    let (rest, build) = match value.split_once('+') {
        Some((rest, build)) => (rest, Some(build)),
        None => (value, None),
    };
    let (core, prerelease) = match rest.split_once('-') {
        Some((core, prerelease)) => (core, Some(prerelease)),
        None => (rest, None),
    };
    let numeric = |part: &str| {
        !part.is_empty()
            && part.bytes().all(|byte| byte.is_ascii_digit())
            && (part == "0" || !part.starts_with('0'))
    };
    let identifiers = |text: &str| {
        text.split('.').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
    };
    let core: Vec<&str> = core.split('.').collect();
    core.len() == 3
        && core.iter().all(|part| numeric(part))
        && prerelease.is_none_or(|text| {
            identifiers(text)
                && text.split('.').all(|part| {
                    !(part.len() > 1
                        && part.starts_with('0')
                        && part.bytes().all(|byte| byte.is_ascii_digit()))
                })
        })
        && build.is_none_or(identifiers)
}

/// Compile `pattern` with the syntax of owner patterns and `[release] version_pattern`:
/// the `regex` crate's, whose matching time is linear in the text. A construct it does
/// not support (look-around, backreferences, atomic groups, conditionals, the flag
/// `(?a)`) is refused here, when the policy loads. The error names the construct and
/// its character position and never the pattern, which may be private.
pub fn compile_expression(pattern: &str, multi_line: bool) -> std::result::Result<Regex, String> {
    let checked = regex_syntax::ParserBuilder::new()
        .multi_line(multi_line)
        .build()
        .parse(pattern);
    if let Err(error) = checked {
        let (construct, offset) = match &error {
            regex_syntax::Error::Parse(error) => {
                (error.kind().to_string(), error.span().start.offset)
            }
            regex_syntax::Error::Translate(error) => {
                (error.kind().to_string(), error.span().start.offset)
            }
            _ => ("unsupported expression".to_owned(), 0),
        };
        let position = pattern
            .get(..offset)
            .map_or(0, |prefix| prefix.chars().count());
        return Err(format!("{construct} at position {position}"));
    }
    RegexBuilder::new(pattern)
        .multi_line(multi_line)
        .build()
        .map_err(|error| match error {
            regex::Error::CompiledTooBig(limit) => {
                format!("the compiled expression exceeds the size limit of {limit} bytes")
            }
            _ => "unsupported expression".to_owned(),
        })
}

/// Parse TOML text; an error reads as the reference's, a message and its line and
/// column, and never quotes the text, which may be private.
pub(crate) fn parse_toml(text: &str) -> std::result::Result<Table, String> {
    text.parse::<Table>().map_err(|error| {
        let message = error.message().trim_end();
        match error.span() {
            Some(span) => {
                let before = text.get(..span.start).unwrap_or(text);
                let line = before.matches('\n').count() + 1;
                let column = before
                    .rsplit('\n')
                    .next()
                    .unwrap_or_default()
                    .chars()
                    .count()
                    + 1;
                format!("{message} (at line {line}, column {column})")
            }
            None => message.to_owned(),
        }
    })
}

// The Python string semantics below are what loading needs; the shared text module
// that ports them for the rules will replace these helpers.

/// Decode UTF-8 as Python's `read_text(encoding="utf-8")` does: strictly, with
/// universal newlines (CRLF and a lone CR read as LF).
pub(crate) fn decode_text(bytes: &[u8]) -> std::result::Result<String, String> {
    let text = std::str::from_utf8(bytes)
        .map_err(|error| format!("the file is not valid UTF-8 (byte {})", error.valid_up_to()))?;
    Ok(if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.to_owned()
    })
}

/// Python's `str.isspace` for one character: Unicode White_Space and the separators
/// U+001C to U+001F.
pub(crate) fn py_isspace(character: char) -> bool {
    character.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&character)
}

/// Python's `str.strip()`.
pub(crate) fn py_strip(text: &str) -> &str {
    text.trim_matches(py_isspace)
}

/// Python's `str.splitlines()`: lines without their ends, split at every line
/// boundary Python knows.
pub(crate) fn py_splitlines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let boundary = rest.char_indices().find(|(_, character)| {
            matches!(
                character,
                '\n' | '\r'
                    | '\u{b}'
                    | '\u{c}'
                    | '\u{1c}'
                    | '\u{1d}'
                    | '\u{1e}'
                    | '\u{85}'
                    | '\u{2028}'
                    | '\u{2029}'
            )
        });
        match boundary {
            None => {
                lines.push(rest);
                break;
            }
            Some((index, character)) => {
                lines.push(&rest[..index]);
                let mut end = index + character.len_utf8();
                if character == '\r' && rest[end..].starts_with('\n') {
                    end += 1;
                }
                rest = &rest[end..];
            }
        }
    }
    lines
}

/// Python's `repr` of a string.
fn py_repr(text: &str) -> String {
    use icu_properties::props::GeneralCategory;
    let categories = icu_properties::CodePointMapData::<GeneralCategory>::new();
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut answer = String::with_capacity(text.len() + 2);
    answer.push(quote);
    for character in text.chars() {
        match character {
            '\\' => answer.push_str("\\\\"),
            '\t' => answer.push_str("\\t"),
            '\n' => answer.push_str("\\n"),
            '\r' => answer.push_str("\\r"),
            _ if character == quote => {
                answer.push('\\');
                answer.push(character);
            }
            ' ' => answer.push(' '),
            _ => {
                let printable = !matches!(
                    categories.get(character),
                    GeneralCategory::Control
                        | GeneralCategory::Format
                        | GeneralCategory::Surrogate
                        | GeneralCategory::PrivateUse
                        | GeneralCategory::Unassigned
                        | GeneralCategory::LineSeparator
                        | GeneralCategory::ParagraphSeparator
                        | GeneralCategory::SpaceSeparator
                );
                let code = u32::from(character);
                match (printable, code) {
                    (true, _) => answer.push(character),
                    (false, ..0x100) => answer.push_str(&format!("\\x{code:02x}")),
                    (false, ..0x10000) => answer.push_str(&format!("\\u{code:04x}")),
                    (false, _) => answer.push_str(&format!("\\U{code:08x}")),
                }
            }
        }
    }
    answer.push(quote);
    answer
}

/// Case folding as Python's `str.casefold`, for comparing names.
pub(crate) fn casefold(text: &str) -> Cow<'_, str> {
    icu_casemap::CaseMapper::new().fold_string(text)
}

#[cfg(test)]
mod tests;
