//! Structural rules: what a repository must not carry, stated without naming anything.
//!
//! Every rule here is a property of the text, not a fact about a machine, person or
//! project. Names come from the caller (the owner's policy), never from this crate: a
//! tool that shipped such a list would publish what it exists to protect.
//!
//! This is the reference's `exposure/rules.py`; each function names the one it ports and
//! gives the same result, which the tests hold to tables Python 3.15.2 produced.

mod patterns;
#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::{BTreeSet, HashSet};

use patterns::Gate;
pub use patterns::{Builtins, Pattern, builtin, builtins};

use crate::text::glob::fnmatchcase;
use crate::text::paths::{PurePosixPath, dirname, escapes, splitext};
use crate::text::pystr::{collapse_whitespace, rstrip_chars, split_whitespace};
use crate::text::unicode::{casefold, lower, normalized};

pub const HOME_DIRECTORY: &str = "home-directory";
pub const ESCAPES_REPOSITORY: &str = "escapes-repository";
pub const FORBIDDEN_KIND: &str = "forbidden-kind";
pub const DECLARED_NAME: &str = "private-value";
pub const PRIVATE_PATH: &str = "private-path";
pub const NOT_IGNORED: &str = "not-ignored";
pub const OWNER_WORKFLOW: &str = "owner-workflow";
pub const PERSONAL_DATA: &str = "personal-data";
pub const INTERNAL_PLANNING: &str = "internal-planning";
pub const AI_ATTRIBUTION: &str = "ai-attribution";
pub const MACHINE_OBSERVATION: &str = "machine-observation";
pub const PROVIDER_SURFACE: &str = "provider-surface";

/// The kinds an owner pattern may report.
pub const PRIVATE_PATTERN_KINDS: [&str; 3] = [OWNER_WORKFLOW, PERSONAL_DATA, MACHINE_OBSERVATION];

/// One owner-supplied semantic rule; its expression never enters public configuration.
/// The owner's policy compiles it; the rules only search with it.
#[derive(Clone, Debug)]
pub struct PrivatePattern {
    pub name: String,
    pub kind: String,
    pub regex: regex::Regex,
}

/// Placeholder accounts that legitimately appear in documentation and on CI runners.
pub const DEFAULT_ALLOWED_USERS: [&str; 4] = ["example", "runner", "runneradmin", "vagrant"];

/// An account written as an address under a domain the standards reserve for
/// documentation is a placeholder by definition: RFC 2606 reserves the three
/// second-level names and the first three suffixes; RFC 6761 adds localhost.
const RESERVED_EXAMPLE_DOMAINS: [&str; 3] = ["example.com", "example.org", "example.net"];
const RESERVED_EXAMPLE_SUFFIXES: [&str; 4] = [".example", ".invalid", ".test", ".localhost"];

/// Prose may print a relative path that does not resolve here: documenting a layout is
/// not depending on one.
const PROSE_SUFFIXES: [&str; 5] = [".md", ".markdown", ".rst", ".txt", ".adoc"];

pub const DEFAULT_FORBIDDEN_SUFFIXES: [&str; 12] = [
    ".bundle",
    ".cer",
    ".crt",
    ".db",
    ".gitbundle",
    ".key",
    ".log",
    ".p12",
    ".pem",
    ".pfx",
    ".sqlite",
    ".sqlite3",
];
pub const DEFAULT_PRIVATE_FILES: [&str; 2] =
    [".publication-owner.toml", ".publication-private-values"];

/// How many places in a file one finding names.
const MAX_PLACES: usize = 5;

/// The configuration file declares the provider contract and the overlay layout; it is
/// not a surface that consumes them.
const CONFIG_FILE: &str = "relkit.toml";

/// A relative path that climbs above the repository has this, in either form below.
const CLIMBING_PATH_NEEDLE: &str = "../";

// The prefilters of the patterns, each naming what a match cannot do without (see
// `Gate`). The home-directory patterns run on a text whose escaped slashes are plain,
// so their needles are looked for in that form; each separator is part of a needle
// because the patterns require one next to the directory name.
const WINDOWS_PROFILE_DIRECTORIES: &[&str] = &[
    "users/",
    "users\\",
    "documents and settings/",
    "documents and settings\\",
];
const POSIX_HOME_DIRECTORIES: &[&str] = &["/users/", "/home/"];
const FILE_SCHEME: &[&str] = &["file:"];
// Joined from two pieces: quoted whole, it would read as a root home directory to the
// audit of this source.
const ROOT_DIRECTORY: &[&str] = &[concat!("/", "root")];
// One needle per alternative of the vendor names; the `agent` of "ai agent" and "coding
// agent" is the part every spelling shares.
const AI_VENDOR_NEEDLES: &[&str] = &[
    "claude", "codex", "chatgpt", "copilot", "gemini", "cursor", "windsurf", "devin", "agent",
];
const WINDOWS_USER_ROOT_GATE: Gate = Gate(&[WINDOWS_PROFILE_DIRECTORIES]);
const POSIX_USER_ROOT_GATE: Gate = Gate(&[POSIX_HOME_DIRECTORIES]);
const FILE_URI_USER_ROOT_GATE: Gate = Gate(&[FILE_SCHEME, POSIX_HOME_DIRECTORIES]);
const ROOT_HOME_GATE: Gate = Gate(&[ROOT_DIRECTORY]);
const FILE_URI_ROOT_HOME_GATE: Gate = Gate(&[FILE_SCHEME, ROOT_DIRECTORY]);
const INTERNAL_PLANNING_GATES: [Gate; 3] = [
    Gate(&[&["card"], &[":"]]),
    Gate(&[&["card"], &["#"]]),
    Gate(&[&["<!--"], &["kb:"]]),
];
const AI_ATTRIBUTION_GATES: [Gate; 2] = [
    Gate(&[
        &[
            "co-authored-by:",
            "generated-by:",
            "reviewed-by:",
            "tested-by:",
        ],
        AI_VENDOR_NEEDLES,
    ]),
    Gate(&[
        &[
            "generated",
            "written",
            "reviewed",
            "tested",
            "created",
            "assisted",
        ],
        AI_VENDOR_NEEDLES,
    ]),
];
const MACHINE_OBSERVATION_GATES: [Gate; 2] = [
    Gate(&[&["workstation"]]),
    Gate(&[&["workstation", "installation"]]),
];

/// One file's text in the forms the rules compare against (`_Prepared`), built once
/// and shared by every rule, declared name and provider.
pub struct PreparedText<'t> {
    original: &'t str,
    normalized: Cow<'t, str>,
    folded: String,
    scan: OnceCell<String>,
    collapsed: OnceCell<String>,
}

impl<'t> PreparedText<'t> {
    pub fn new(text: &'t str) -> Self {
        let normalized = normalized(text);
        let folded = casefold(&normalized).into_owned();
        PreparedText {
            original: text,
            normalized,
            folded,
            scan: OnceCell::new(),
            collapsed: OnceCell::new(),
        }
    }

    /// The folded text with every whitespace run reduced to one space.
    fn collapsed(&self) -> &str {
        self.collapsed
            .get_or_init(|| collapse_whitespace(&self.folded).into_owned())
    }

    /// The text a gate looks in (`_gate_text`). Case-insensitive matching treats the
    /// dotless U+0131 and the dotted capital U+0130 as an `i`, but casefolding leaves
    /// the first and turns the second into `i` and a combining dot; both become `i`
    /// here, so a literal with an `i` is found wherever a pattern would match it.
    fn scan(&self) -> &str {
        self.scan.get_or_init(|| gate_text(&self.folded))
    }

    /// Whether whitespace wrapping hides a declared value from raw matching
    /// (`contains_wrapped_declared_name`).
    pub fn contains_wrapped_declared_name(&self, names: &[String]) -> bool {
        // Wrapping only reflows whitespace, so a value hidden by it still has every one
        // of its words in the text; the collapsed copy is built only for a text that has.
        names
            .iter()
            .filter(|name| split_whitespace(name).len() > 1)
            .any(|name| {
                let folded = folded_value(name);
                !self.folded.contains(folded.as_str())
                    && split_whitespace(&folded)
                        .iter()
                        .all(|word| self.folded.contains(word))
                    && self
                        .collapsed()
                        .contains(collapse_whitespace(&folded).as_ref())
            })
    }

    /// Whether a declared value occurs, even with its whitespace rewrapped.
    fn declares(&self, names: &[String]) -> bool {
        names
            .iter()
            .any(|name| self.folded.contains(folded_value(name).as_str()))
            || self.contains_wrapped_declared_name(names)
    }

    /// Where matches starting at `starts` in `path_text`, the normalized text with `\\/`
    /// read as `/`, stand in the file: one place per line, without what matched. Only
    /// the first `lines` lines are the file's own; a match past them has no place.
    fn places(&self, path_text: &str, mut starts: Vec<usize>, lines: usize) -> String {
        starts.sort_unstable();
        let mut original = self.original.split('\n');
        let mut plain = self.normalized.split('\n');
        let mut places: Vec<String> = Vec::new();
        let mut starts = starts.into_iter().peekable();
        let mut line_start = 0;
        for (index, line) in path_text.split('\n').enumerate().take(lines) {
            let line_end = line_start + line.len();
            let (written, read) = (original.next(), plain.next().unwrap_or_default());
            let first = starts.next_if(|start| *start <= line_end);
            while starts.next_if(|start| *start <= line_end).is_some() {}
            if let Some(start) = first {
                let mut place = format!("line {}", index + 1);
                // A line normalization changed has no column a reader would count.
                if written == Some(read) {
                    let offset = start - line_start;
                    let unescaped = read
                        .match_indices("\\/")
                        .enumerate()
                        .take_while(|(earlier, (at, _))| at - earlier < offset)
                        .count();
                    let column = read[..offset + unescaped].chars().count() + 1;
                    place.push_str(&format!(", column {column}"));
                }
                places.push(place);
            }
            line_start = line_end + 1;
        }
        let more = places.len().saturating_sub(MAX_PLACES);
        places.truncate(MAX_PLACES);
        if more > 0 {
            places.push(format!("{more} more line(s)"));
        }
        places.join("; ")
    }

    fn provider_surface(&self, relative_path: &str, providers: &[(String, Vec<String>)]) -> String {
        // The public configuration is the declaration of the provider contract, not a
        // product surface; requiring adopters to allow it would make every valid
        // declaration reject itself.
        let normalized_path = normalized(relative_path);
        if normalized_path == CONFIG_FILE {
            return String::new();
        }
        for (provider, surfaces) in providers {
            if self.declares(std::slice::from_ref(provider))
                && !surfaces
                    .iter()
                    .any(|surface| fnmatchcase(&normalized_path, &normalized(surface)))
            {
                return format!("provider {provider} is outside its declared surfaces");
            }
        }
        String::new()
    }

    /// Stable finding kinds with non-sensitive explanations, in the order the reference
    /// reports them (`text_findings`).
    pub fn findings(&self, options: &TextOptions<'_>) -> Findings {
        let allowed: HashSet<String> = DEFAULT_ALLOWED_USERS
            .iter()
            .map(|user| (*user).to_owned())
            .chain(options.allowed_users.iter().map(|user| folded_value(user)))
            .collect();
        let mut found = Findings::default();
        let builtins = builtins();
        let searchable: &str = &self.normalized;
        let path_text = searchable.replace("\\/", "/");
        let scan = self.scan();
        let path_scan = scan.replace("\\/", "/");

        let user_roots = [
            (&builtins.windows_user_root, WINDOWS_USER_ROOT_GATE),
            (&builtins.unc_user_root, WINDOWS_USER_ROOT_GATE),
            (&builtins.windows_compat_user_root, WINDOWS_USER_ROOT_GATE),
            (&builtins.posix_user_root, POSIX_USER_ROOT_GATE),
            (&builtins.file_uri_user_root, FILE_URI_USER_ROOT_GATE),
        ];
        let start = |captures: &regex::Captures<'_>| captures.get(0).expect("group 0").start();
        let mut homes: Vec<usize> = Vec::new();
        for (pattern, gate) in user_roots {
            if gate.admits(&path_scan) {
                homes.extend(
                    pattern
                        .captures_iter(&path_text)
                        .filter(|captures| !is_placeholder(&captures[1], &allowed))
                        .map(|captures| start(&captures)),
                );
            }
        }
        let root_homes = [
            (&builtins.root_home, ROOT_HOME_GATE),
            (&builtins.file_uri_root_home, FILE_URI_ROOT_HOME_GATE),
        ];
        for (pattern, gate) in root_homes {
            if gate.admits(&path_scan) {
                homes.extend(
                    pattern
                        .captures_iter(&path_text)
                        .map(|captures| start(&captures)),
                );
            }
        }
        if !homes.is_empty() {
            found.set(
                HOME_DIRECTORY,
                &self.places(&path_text, homes, options.lines),
            );
        }

        let relative_path = options.relative_path;
        let checks_relative_paths = !PROSE_SUFFIXES
            .contains(&lower(splitext(relative_path).1).as_ref())
            && relative_path != CONFIG_FILE;
        if checks_relative_paths && searchable.contains(CLIMBING_PATH_NEEDLE) {
            // A path behind a variable such as ${PROJECT_DIR}/ is anchored at the root
            // the variable names; any other resolves from the file's own directory.
            let directory = dirname(relative_path);
            if builtins
                .variable_anchored_path
                .captures_iter(searchable)
                .any(|captures| escapes(&captures[1], ""))
                || builtins
                    .file_relative_path
                    .captures_iter(searchable)
                    .any(|captures| escapes(&captures[1], directory))
            {
                found.set(ESCAPES_REPOSITORY, "");
            }
        }

        if self.declares(options.names) {
            found.set(DECLARED_NAME, "");
        }
        if self.declares(options.owner_workflows) {
            found.set(OWNER_WORKFLOW, "declared by the private owner policy");
        }
        for pattern in options.private_patterns {
            if pattern.regex.is_match(searchable) {
                found.set_default(&pattern.kind, "matched a private owner rule");
            }
        }
        // Each pattern runs only where its gate admits the text.
        let gated = |patterns: &[Pattern], gates: &[Gate]| {
            patterns
                .iter()
                .zip(gates)
                .any(|(pattern, gate)| gate.admits(scan) && pattern.search(searchable))
        };
        if options.forbid_internal_planning
            && gated(&builtins.internal_planning, &INTERNAL_PLANNING_GATES)
        {
            found.set(
                INTERNAL_PLANNING,
                "internal card or knowledge-base reference",
            );
        }
        if options.forbid_ai_attribution && gated(&builtins.ai_attribution, &AI_ATTRIBUTION_GATES) {
            found.set(AI_ATTRIBUTION, "machine authorship or review attribution");
        }
        if options.forbid_machine_observations
            && gated(&builtins.machine_observation, &MACHINE_OBSERVATION_GATES)
        {
            found.set(
                MACHINE_OBSERVATION,
                "observation about the owner's workstation",
            );
        }

        let detail = self.provider_surface(relative_path, options.providers);
        if !detail.is_empty() {
            found.set(PROVIDER_SURFACE, &detail);
        }
        found
    }
}

fn gate_text(folded: &str) -> String {
    folded.replace('\u{131}', "i").replace("i\u{307}", "i")
}

/// A policy value as the rules compare it: normalized and casefolded.
fn folded_value(value: &str) -> String {
    casefold(&normalized(value)).into_owned()
}

fn is_placeholder(account: &str, allowed: &HashSet<String>) -> bool {
    let lowered = folded_value(account);
    if allowed.contains(&lowered) {
        return true;
    }
    match lowered.split_once('@') {
        Some((_, domain)) if !domain.is_empty() => {
            RESERVED_EXAMPLE_DOMAINS.contains(&domain)
                || RESERVED_EXAMPLE_SUFFIXES
                    .iter()
                    .any(|suffix| domain.ends_with(suffix))
        }
        _ => false,
    }
}

/// What a text is checked against besides the builtin patterns. The defaults check the
/// text as a file at the repository root with no owner policy.
#[derive(Clone, Copy, Debug, Default)]
pub struct TextOptions<'a> {
    /// The file's own path within the repository; a relative path in the text resolves
    /// from its directory.
    pub relative_path: &'a str,
    pub names: &'a [String],
    pub owner_workflows: &'a [String],
    pub private_patterns: &'a [PrivatePattern],
    /// Placeholder accounts in addition to `DEFAULT_ALLOWED_USERS`.
    pub allowed_users: &'a [String],
    pub forbid_ai_attribution: bool,
    pub forbid_internal_planning: bool,
    pub forbid_machine_observations: bool,
    /// Each provider with the globs of the paths that may name it, in declared order.
    pub providers: &'a [(String, Vec<String>)],
    /// How many lines of the text, from its start, are the file's own lines
    /// (`text::decode::Decoded::lines`): only there does a finding name its place.
    pub lines: usize,
}

/// Finding kinds with their details, in the order they were first found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Findings(Vec<(String, String)>);

impl Findings {
    /// Records a kind, replacing the detail of one already found but keeping its place.
    pub fn set(&mut self, kind: &str, detail: &str) {
        match self.0.iter_mut().find(|(known, _)| known == kind) {
            Some(entry) => entry.1 = detail.to_owned(),
            None => self.0.push((kind.to_owned(), detail.to_owned())),
        }
    }

    /// Records a kind not found yet.
    pub fn set_default(&mut self, kind: &str, detail: &str) {
        if !self.contains(kind) {
            self.0.push((kind.to_owned(), detail.to_owned()));
        }
    }

    pub fn contains(&self, kind: &str) -> bool {
        self.0.iter().any(|(known, _)| known == kind)
    }

    pub fn detail(&self, kind: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(known, _)| known == kind)
            .map(|(_, detail)| detail.as_str())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Each kind with its detail, in the order found.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0
            .iter()
            .map(|(kind, detail)| (kind.as_str(), detail.as_str()))
    }

    pub fn kinds(&self) -> BTreeSet<String> {
        self.0.iter().map(|(kind, _)| kind.clone()).collect()
    }
}

/// `text_findings`: the kinds of non-publishable material a file's text carries, with
/// non-sensitive explanations.
pub fn text_findings(text: &str, options: &TextOptions<'_>) -> Findings {
    PreparedText::new(text).findings(options)
}

/// `kinds_in_text`: the kinds alone.
pub fn kinds_in_text(text: &str, options: &TextOptions<'_>) -> BTreeSet<String> {
    text_findings(text, options).kinds()
}

/// `contains_wrapped_declared_name`.
pub fn contains_wrapped_declared_name(text: &str, names: &[String]) -> bool {
    PreparedText::new(text).contains_wrapped_declared_name(names)
}

/// `provider_surface_finding`: why a provider named in this file is outside its
/// declared surfaces, or nothing.
pub fn provider_surface_finding(
    text: &str,
    relative_path: &str,
    providers: &[(String, Vec<String>)],
) -> String {
    PreparedText::new(text).provider_surface(relative_path, providers)
}

/// `is_ai_identity`: whether a Git `Name <email>` identity names an AI tool or coding
/// agent. Git records a commit's author and committer outside its message, so the
/// attribution patterns never see an agent set as either one.
pub fn is_ai_identity(identity: &str) -> bool {
    builtins().ai_identity.search(&normalized(identity))
}

/// `is_owner_policy_path`: the two private policy file names are unconditional
/// publication exclusions, in any directory.
pub fn is_owner_policy_path(relative: &str) -> bool {
    let normalized = normalized(relative);
    DEFAULT_PRIVATE_FILES.contains(&casefold(PurePosixPath::new(&normalized).name()).as_ref())
}

/// What a path is checked against besides the builtin suffixes and file names.
#[derive(Clone, Copy, Debug, Default)]
pub struct PathOptions<'a> {
    pub names: &'a [String],
    pub owner_workflows: &'a [String],
    pub forbidden_suffixes: &'a [String],
    pub private_paths: &'a [String],
    pub private_files: &'a [String],
    pub private_suffixes: &'a [String],
    pub providers: &'a [(String, Vec<String>)],
}

/// `kinds_in_path`: the kinds a path carries on its own, before its content is read.
///
/// A private path is the blunt instrument and the important one: judging files by
/// content cannot keep a whole surface out, because the next file added to it is judged
/// from scratch; declaring the surface private settles it for every file, now and later.
pub fn kinds_in_path(relative: &str, options: &PathOptions<'_>) -> BTreeSet<&'static str> {
    let posix = PurePosixPath::new(relative).as_posix();
    let normalized_path = normalized(&posix);
    let normalized_folded = casefold(&normalized_path);
    let path = PurePosixPath::new(&normalized_path);
    let suffix = lower(path.suffix());
    let folded = folded_value(relative);
    let mut kinds = BTreeSet::new();
    if options
        .names
        .iter()
        .any(|name| folded.contains(folded_value(name).as_str()))
    {
        kinds.insert(DECLARED_NAME);
    }
    if options
        .owner_workflows
        .iter()
        .any(|name| folded.contains(folded_value(name).as_str()))
    {
        kinds.insert(OWNER_WORKFLOW);
    }
    for (provider, surfaces) in options.providers {
        if folded.contains(folded_value(provider).as_str())
            && !surfaces
                .iter()
                .any(|item| fnmatchcase(&normalized_path, &normalized(item)))
        {
            kinds.insert(PROVIDER_SURFACE);
        }
    }
    if DEFAULT_FORBIDDEN_SUFFIXES.contains(&suffix.as_ref())
        || options
            .forbidden_suffixes
            .iter()
            .any(|item| lower(item) == suffix)
    {
        kinds.insert(FORBIDDEN_KIND);
    }
    let folded_posix = |item: &str| folded_value(&PurePosixPath::new(item).as_posix());
    let private_roots: Vec<String> = options
        .private_paths
        .iter()
        .filter(|item| !item.is_empty())
        .map(|item| folded_posix(rstrip_chars(item, "/")))
        .collect();
    let in_private_file = options
        .private_files
        .iter()
        .filter(|item| !item.is_empty())
        .any(|item| folded_posix(item) == normalized_folded);
    let basename = casefold(path.name());
    if DEFAULT_PRIVATE_FILES.contains(&basename.as_ref())
        || in_private_file
        || private_roots.iter().any(|root| {
            normalized_folded == root.as_str()
                || normalized_folded
                    .strip_prefix(root.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        })
        || options
            .private_suffixes
            .iter()
            .any(|item| normalized_folded.ends_with(folded_value(item).as_str()))
    {
        kinds.insert(PRIVATE_PATH);
    }
    kinds
}
