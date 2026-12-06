//! The record of the native guard, `guard.toml` format 1, and the sets of digests it
//! holds.
//!
//! For each guarded input the record holds a set: every digest a live worktree carried
//! when the owner reviewed it, or `absent` for an optional input such a worktree did not
//! have. `[accepted]` holds the inputs of both layouts; `[legacy]` holds the zipapp of
//! the trees still on the zipapp layout, which take the pin and the wrappers' place,
//! and the zipapp a tree moved to the native build had, which a branch from before the
//! move still carries (`guard::install` adds it from the move's record). A set per
//! input accepts a combination of reviewed files no single tree had; exact
//! combinations would ask for a review of every new one.
//!
//! [`Sets`] builds the sets from the live worktrees of a repository and lists what a new
//! record adds and what it drops: a digest no live worktree carries any more leaves its
//! set. Only a file that is not found is absent ([`State`]).

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use super::{hex_digest, repository_path, same_path};
use crate::config::{self, CONFIG_NAME, Config};
use crate::git;
use crate::pin::{self, Layout};
use crate::process::Cancel;

/// The word a set holds for an optional input the reviewed tree did not have.
pub const ABSENT: &str = "absent";
/// The format of the record this implementation reads and writes.
pub const FORMAT: i64 = 1;
/// The native hook template the record goes with.
pub const TEMPLATE: i64 = 1;

/// The wrapper scripts a tree on the pin layout carries; both are guarded inputs.
pub const SH_WRAPPER_PATH: &str = ".github/relkit";
pub const PS1_WRAPPER_PATH: &str = ".github/relkit.ps1";

/// How long one Git command of the record's builder may take.
const GIT_TIMEOUT: Duration = Duration::from_secs(30);

/// The section of the record that holds an input's set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    /// `[accepted]`: the inputs of either layout.
    Accepted,
    /// `[legacy]`: the zipapp of trees still on the zipapp layout.
    Legacy,
}

impl Section {
    pub fn name(self) -> &'static str {
        match self {
            Section::Accepted => "accepted",
            Section::Legacy => "legacy",
        }
    }
}

/// The record `guard.toml`, format 1.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    format: i64,
    template: i64,
    /// The digest of the copy of the sh wrapper the hooks run.
    pub wrapper: String,
    /// The digest of the copy of the pin that copy reads.
    pub pin: String,
    #[serde(default)]
    accepted: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    legacy: BTreeMap<String, Vec<String>>,
}

impl Record {
    /// The set of digests `section` holds for `input`, if it holds one.
    pub fn set(&self, section: Section, input: &str) -> Option<&[String]> {
        self.section(section).get(input).map(Vec::as_slice)
    }

    fn section(&self, section: Section) -> &BTreeMap<String, Vec<String>> {
        match section {
            Section::Accepted => &self.accepted,
            Section::Legacy => &self.legacy,
        }
    }

    /// Every input the record holds a set for, by section and name. The guard judges a
    /// tree by the inputs of its own layout and policy ([`inputs`]), so a set no tree's
    /// inputs name any more is only dropped.
    pub fn inputs(&self) -> impl Iterator<Item = (Section, &str)> {
        let accepted = self
            .accepted
            .keys()
            .map(|input| (Section::Accepted, input.as_str()));
        let legacy = self
            .legacy
            .keys()
            .map(|input| (Section::Legacy, input.as_str()));
        accepted.chain(legacy)
    }

    /// The text of the record, byte for byte the same for the same record: inputs in
    /// name order, each set's digests in order, and `[legacy]` only when it holds a set.
    pub fn to_text(&self) -> String {
        let mut text = String::from(
            "# The native release-kit guard: the reviewed copies beside this file and, for\n\
             # each guarded input, every digest a live worktree carried when it was reviewed.\n",
        );
        text.push_str(&format!(
            "format = {}\ntemplate = {}\nwrapper = {}\npin = {}\n",
            self.format,
            self.template,
            quoted(&self.wrapper),
            quoted(&self.pin)
        ));
        for (section, sets) in [
            (Section::Accepted, &self.accepted),
            (Section::Legacy, &self.legacy),
        ] {
            if section == Section::Legacy && sets.is_empty() {
                continue;
            }
            text.push_str(&format!("\n[{}]\n", section.name()));
            for (input, digests) in sets {
                let digests: Vec<String> = digests.iter().map(|digest| quoted(digest)).collect();
                text.push_str(&format!("{} = [{}]\n", quoted(input), digests.join(", ")));
            }
        }
        text
    }
}

/// `text` as a TOML basic string.
fn quoted(text: &str) -> String {
    let mut quoted = String::from('"');
    for character in text.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '\t' => quoted.push_str("\\t"),
            '\r' => quoted.push_str("\\r"),
            '\u{0}'..='\u{1f}' | '\u{7f}' => {
                quoted.push_str(&format!("\\u{:04X}", u32::from(character)));
            }
            _ => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

/// The record from the bytes of `guard.toml`, or why it is not one of format 1.
pub fn parse(bytes: &[u8]) -> Result<Record, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "it is not UTF-8".to_owned())?;
    let record: Record = toml::from_str(text).map_err(|error| error.message().to_owned())?;
    if record.format != FORMAT {
        return Err(format!("format {} is not format {FORMAT}", record.format));
    }
    if record.template != TEMPLATE {
        return Err(format!(
            "template {} is not template {TEMPLATE}",
            record.template
        ));
    }
    for (name, digest) in [("wrapper", &record.wrapper), ("pin", &record.pin)] {
        if !is_digest(digest) {
            return Err(format!("{name} is not a SHA-256 digest"));
        }
    }
    for (input, digests) in record.accepted.iter().chain(&record.legacy) {
        if let Some(bad) = digests
            .iter()
            .find(|digest| !is_digest(digest) && *digest != ABSENT)
        {
            return Err(format!(
                "the set of {input} holds {bad:?}, neither a SHA-256 digest nor \"{ABSENT}\""
            ));
        }
    }
    Ok(record)
}

pub(crate) fn is_digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// One guarded input of a tree: its path, the section that holds its set and whether it
/// may be absent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    pub path: String,
    pub section: Section,
    pub optional: bool,
}

/// The guarded inputs of a tree on `layout`: the policy, the secret policy, which alone
/// may be absent, and the release workflow when there is one; then, on the pin layout,
/// the pin and both wrappers, which CI and the maintainer run, and on the zipapp layout
/// the zipapp in their place.
pub fn inputs(config: &Config, layout: Layout) -> Vec<Input> {
    let accepted = |path: &str, optional: bool| Input {
        path: path.to_owned(),
        section: Section::Accepted,
        optional,
    };
    let mut inputs = vec![
        accepted(CONFIG_NAME, false),
        accepted(&config.exposure.betterleaks_config, true),
    ];
    // A local publisher has no workflow, and an empty name would name the root.
    if let Some(release) = &config.release
        && !release.workflow.is_empty()
    {
        inputs.push(accepted(&release.workflow, false));
    }
    match layout {
        Layout::Pin => inputs.extend(
            [pin::PIN_PATH, SH_WRAPPER_PATH, PS1_WRAPPER_PATH].map(|path| accepted(path, false)),
        ),
        Layout::Zipapp => inputs.push(Input {
            path: pin::ZIPAPP_PATH.to_owned(),
            section: Section::Legacy,
            optional: false,
        }),
        Layout::Neither => {}
    }
    let mut unique: Vec<Input> = Vec::new();
    for input in inputs {
        // A setting naming a file twice guards it once, as the first role names it.
        if !unique.iter().any(|known| known.path == input.path) {
            unique.push(input);
        }
    }
    unique
}

/// What a tree holds for one guarded input.
#[derive(Debug)]
pub enum State {
    /// The entry of its set: the file's SHA-256 digest, or [`ABSENT`] for an optional
    /// input that is not found.
    Entry(String),
    /// A required input that is not found.
    Missing,
    /// Any other answer about the file: a directory in its place, a permission error.
    /// It is not the absence the record holds, so the guard refuses it.
    Unexaminable(std::io::Error),
}

/// The state of an input from the answer to reading it. Only "not found" is absence.
pub fn classify(read: std::io::Result<Vec<u8>>, optional: bool) -> State {
    match read {
        Ok(bytes) => State::Entry(hex_digest(&bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound && optional => {
            State::Entry(ABSENT.to_owned())
        }
        Err(error) if error.kind() == ErrorKind::NotFound => State::Missing,
        Err(error) => State::Unexaminable(error),
    }
}

/// The inputs among `inputs` whose path is one of `paths`, as Git names a path: from
/// the top of the tree, with `/` between its parts. A setting that names the file with
/// `./` or a doubled `/` still names it.
pub fn touched(inputs: Vec<Input>, paths: &[String]) -> Vec<Input> {
    inputs
        .into_iter()
        .filter(|input| {
            let parts: Vec<&str> = input
                .path
                .split('/')
                .filter(|part| !part.is_empty() && *part != ".")
                .collect();
            let name = parts.join("/");
            paths.contains(&name)
        })
        .collect()
}

/// The state of every guarded input of the tree at `root`, read in this process.
pub fn observe(root: &Path, config: &Config, layout: Layout) -> Vec<(Input, State)> {
    observe_each(root, inputs(config, layout))
}

/// The state of each of `inputs` in the tree at `root`, read in this process.
pub fn observe_each(root: &Path, inputs: Vec<Input>) -> Vec<(Input, State)> {
    inputs
        .into_iter()
        .map(|input| {
            let state = classify(
                std::fs::read(repository_path(root, &input.path)),
                input.optional,
            );
            (input, state)
        })
        .collect()
}

/// The sets of a record, built from the live worktrees: each digest with the worktrees
/// that carry it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Sets {
    sets: BTreeMap<(Section, String), BTreeMap<String, Vec<PathBuf>>>,
}

/// What a new record changes in the sets of the one before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// A digest the previous record did not accept, with the worktrees that carry it.
    Added {
        section: Section,
        input: String,
        digest: String,
        worktrees: Vec<PathBuf>,
    },
    /// A digest the previous record accepted and no live worktree carries any more.
    Dropped {
        section: Section,
        input: String,
        digest: String,
    },
}

/// The sets of the live worktrees of a repository, and the worktrees no set took.
#[derive(Debug)]
pub struct Built {
    pub sets: Sets,
    /// Each live worktree on neither layout, which the guard cannot judge, with why.
    pub skipped: Vec<(PathBuf, String)>,
}

impl Built {
    /// Take the worktree at `root`, on neither layout, which [`build`] skipped, as it is
    /// about to get its first pin (`relkit update --init`): its inputs other than the pin
    /// and the wrappers, which the installation then records as it is about to write them.
    pub fn take_unpinned(
        &mut self,
        root: &Path,
        config: &Config,
        cancel: &Cancel,
    ) -> Result<(), String> {
        let skipped = self
            .skipped
            .iter()
            .position(|(worktree, _)| same_path(worktree, root));
        // Spelled as the other worktrees are, as `build` would have taken it.
        let worktree = match skipped {
            Some(at) => self.skipped.remove(at).0,
            None => root.to_path_buf(),
        };
        let observed = observe(&worktree, config, Layout::Neither);
        self.sets
            .take(&worktree, observed, |path| tracked(&worktree, path, cancel))
    }
}

impl Sets {
    /// Accept `entry` for `input` in `section`, as `worktree` carries it.
    pub fn add(&mut self, section: Section, input: &str, entry: &str, worktree: &Path) {
        let carriers = self
            .sets
            .entry((section, input.to_owned()))
            .or_default()
            .entry(entry.to_owned())
            .or_default();
        if !carriers.iter().any(|known| known == worktree) {
            carriers.push(worktree.to_path_buf());
        }
    }

    /// Each digest the set of `input` in `section` holds, with the worktrees that carry
    /// it, in digest order.
    pub fn carriers(&self, section: Section, input: &str) -> Vec<(&str, &[PathBuf])> {
        self.sets
            .get(&(section, input.to_owned()))
            .map(|digests| {
                digests
                    .iter()
                    .map(|(digest, worktrees)| (digest.as_str(), worktrees.as_slice()))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Make `worktree` carry `entry` for `input` in `section` in place of what it carries
    /// now, as a command that is about to write that input there records it; a digest no
    /// worktree carries any more leaves the set.
    pub fn replace(&mut self, section: Section, input: &str, worktree: &Path, entry: &str) {
        let spelled = self
            .forget(section, input, worktree)
            .unwrap_or_else(|| worktree.to_path_buf());
        self.add(section, input, entry, &spelled);
    }

    /// Make `worktree` carry nothing for `input` in `section`, as a command that is about
    /// to remove that input there records it; a digest no worktree carries any more
    /// leaves the set, and a set left empty leaves the record. Returns the worktree as
    /// the sets spelled it, when they had it.
    pub fn forget(&mut self, section: Section, input: &str, worktree: &Path) -> Option<PathBuf> {
        let key = (section, input.to_owned());
        let digests = self.sets.get_mut(&key)?;
        let mut spelled = None;
        for carriers in digests.values_mut() {
            if let Some(known) = carriers.iter().find(|known| same_path(known, worktree)) {
                spelled = Some(known.clone());
            }
            carriers.retain(|known| !same_path(known, worktree));
        }
        digests.retain(|_, carriers| !carriers.is_empty());
        if digests.is_empty() {
            self.sets.remove(&key);
        }
        spelled
    }

    /// Take every input of one worktree, refusing, by the worktree and the file, an
    /// input the record cannot hold: a required one that is missing, or one that cannot
    /// be examined. `tracked` answers whether Git tracks an absent optional input in
    /// that worktree's index: such a file was deleted from the worktree, not left out,
    /// and is not recorded as absent.
    pub fn take(
        &mut self,
        worktree: &Path,
        observed: Vec<(Input, State)>,
        mut tracked: impl FnMut(&str) -> Result<bool, String>,
    ) -> Result<(), String> {
        for (input, state) in observed {
            match state {
                State::Entry(entry) => {
                    if entry == ABSENT && tracked(&input.path)? {
                        return Err(format!(
                            "{} is tracked in {} but missing from its worktree, so it is not \
                             recorded as absent; restore it, or remove it from the index",
                            input.path,
                            worktree.display()
                        ));
                    }
                    self.add(input.section, &input.path, &entry, worktree);
                }
                State::Missing => {
                    return Err(format!(
                        "{} is missing from {}; a required guarded input cannot be recorded",
                        input.path,
                        worktree.display()
                    ));
                }
                State::Unexaminable(error) => {
                    return Err(format!(
                        "{} in {} cannot be examined: {error}",
                        input.path,
                        worktree.display()
                    ));
                }
            }
        }
        Ok(())
    }

    /// The record of these sets beside copies with these digests.
    pub fn record(&self, wrapper: &str, pin: &str) -> Record {
        let mut record = Record {
            format: FORMAT,
            template: TEMPLATE,
            wrapper: wrapper.to_owned(),
            pin: pin.to_owned(),
            accepted: BTreeMap::new(),
            legacy: BTreeMap::new(),
        };
        for ((section, input), digests) in &self.sets {
            let target = match section {
                Section::Accepted => &mut record.accepted,
                Section::Legacy => &mut record.legacy,
            };
            target.insert(input.clone(), digests.keys().cloned().collect());
        }
        record
    }

    /// What a record of these sets changes against `previous`: each digest it adds with
    /// the worktrees that carry it, then each one it drops, in section and name order.
    pub fn changes(&self, previous: Option<&Record>) -> Vec<Change> {
        let accepted = |section: Section, input: &str, digest: &str| {
            previous
                .and_then(|record| record.set(section, input))
                .is_some_and(|set| set.iter().any(|known| known == digest))
        };
        let mut changes = Vec::new();
        for ((section, input), digests) in &self.sets {
            for (digest, worktrees) in digests {
                if !accepted(*section, input, digest) {
                    changes.push(Change::Added {
                        section: *section,
                        input: input.clone(),
                        digest: digest.clone(),
                        worktrees: worktrees.clone(),
                    });
                }
            }
        }
        let Some(previous) = previous else {
            return changes;
        };
        for (section, input) in previous.inputs() {
            let carried = self.sets.get(&(section, input.to_owned()));
            for digest in previous.set(section, input).unwrap_or_default() {
                if !carried.is_some_and(|digests| digests.contains_key(digest)) {
                    changes.push(Change::Dropped {
                        section,
                        input: input.to_owned(),
                        digest: digest.clone(),
                    });
                }
            }
        }
        changes
    }
}

/// Build the sets from every live worktree of the repository at `root`: one Git
/// process lists them, the inputs are read in this process, and Git is asked again only
/// whether an absent optional input is tracked.
pub fn build(root: &Path, cancel: &Cancel) -> Result<Built, String> {
    let listed = git_stdout(
        root,
        &["worktree", "list", "--porcelain", "-z"],
        cancel,
        "the worktrees cannot be listed",
    )?;
    let mut built = Built {
        sets: Sets::default(),
        skipped: Vec::new(),
    };
    for listed in live_worktrees(&listed) {
        // Spelled as the tree a command runs in is, which Git lists with `/` on Windows.
        let worktree = crate::owner::resolve(&listed);
        if !worktree.is_dir() {
            built
                .skipped
                .push((worktree, "its directory is not there".to_owned()));
            continue;
        }
        let layout = pin::layout(&worktree)
            .map_err(|fault| format!("worktree {}: {fault}", worktree.display()))?;
        if layout == Layout::Neither {
            built.skipped.push((
                worktree,
                format!("it has neither {} nor {}", pin::PIN_PATH, pin::ZIPAPP_PATH),
            ));
            continue;
        }
        let config = config::load(&worktree)
            .map_err(|error| format!("worktree {}: {error}", worktree.display()))?;
        let observed = observe(&worktree, &config, layout);
        built
            .sets
            .take(&worktree, observed, |path| tracked(&worktree, path, cancel))?;
    }
    Ok(built)
}

/// The live worktrees in the output of `git worktree list --porcelain -z`: every one
/// but a bare repository and a worktree Git reports as prunable.
pub fn live_worktrees(listed: &[u8]) -> Vec<PathBuf> {
    let mut live = Vec::new();
    let text = String::from_utf8_lossy(listed);
    let mut current: Option<PathBuf> = None;
    let mut dead = false;
    let mut finish = |current: &mut Option<PathBuf>, dead: &mut bool| {
        if let Some(path) = current.take()
            && !*dead
        {
            live.push(path);
        }
        *dead = false;
    };
    for line in text.split('\0') {
        if line.is_empty() {
            // An empty field ends one worktree's record.
            finish(&mut current, &mut dead);
        } else if let Some(path) = line.strip_prefix("worktree ") {
            finish(&mut current, &mut dead);
            current = Some(PathBuf::from(path));
        } else if line == "bare" || line == "prunable" || line.starts_with("prunable ") {
            dead = true;
        }
    }
    finish(&mut current, &mut dead);
    live
}

/// Whether Git tracks `relative` in the index of `worktree`.
fn tracked(worktree: &Path, relative: &str, cancel: &Cancel) -> Result<bool, String> {
    let listed = git_stdout(
        worktree,
        &["--literal-pathspecs", "ls-files", "-z", "--", relative],
        cancel,
        "the index cannot be read",
    )?;
    Ok(!listed.is_empty())
}

fn git_stdout(
    root: &Path,
    arguments: &[&str],
    cancel: &Cancel,
    unavailable: &str,
) -> Result<Vec<u8>, String> {
    let named = arguments
        .iter()
        .find(|argument| !argument.starts_with('-'))
        .copied()
        .unwrap_or("");
    let output = git::run_bounded(
        git::command(root, arguments),
        None,
        GIT_TIMEOUT,
        cancel,
        |error| match error {
            git::Unfinished::TimedOut => format!(
                "git {named} timed out after {}s in {}",
                GIT_TIMEOUT.as_secs(),
                root.display()
            ),
            git::Unfinished::CouldNotRun(error) => format!("git {named} could not run: {error}"),
        },
    )
    .map_err(|fault| fault.to_string())?;
    if !output.success() {
        return Err(format!(
            "{unavailable} in {}: {}",
            root.display(),
            output.message("Git failed")
        ));
    }
    Ok(output.stdout)
}

#[cfg(test)]
mod tests;
