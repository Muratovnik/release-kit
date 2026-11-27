//! The native guard of a tree on the pin layout: hooks that start no Python and run the
//! reviewed copy of the wrapper kept in `hooks/relkit-guard/` of the common Git
//! directory, beside the record of the inputs the owner reviewed.
//!
//! `relkit-guard/` holds:
//!
//! - `relkit`, a copy of the sh wrapper, which reads the pin beside it;
//! - `relkit.pin`, a copy of the reviewed pin, so the copy runs the reviewed build;
//! - `guard.toml`, the record: the digests of both copies and, for each guarded input,
//!   the set of digests the owner reviewed, every live worktree's.
//!
//! The check reads the hooks, the copies and the inputs in this process and asks Git
//! once, for the common directory and the hook paths Git runs. A tree on the zipapp
//! layout, or with neither layout, is judged by the parent module as before.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use super::{
    COMMIT_DISPATCHER_MARKER, COMMIT_MARKER, COMPATIBLE_DISPATCHER_MARKER, dispatcher_problem,
    executable, git_output, hex_digest, repository_path, same_path,
};
use crate::config::{CONFIG_NAME, Config};
use crate::owner;
use crate::pin::{self, Layout};

/// The pre-push hook of the native guard, byte for byte.
pub const PRE_PUSH: &str = "#!/bin/sh\n\
# managed by release-kit: owner publication guard v1\n\
# native guard 1: the reviewed relkit in relkit-guard/ judges this push\n\
exec \"${0%/*}/relkit-guard/relkit\" audit --push --owner --remote \"$1\"\n";

/// The commit-msg hook of the native guard, byte for byte. It is silent on success.
pub const COMMIT_MSG: &str = "#!/bin/sh\n\
# managed by release-kit: owner commit guard v1\n\
# native guard 1: the reviewed relkit in relkit-guard/ judges this commit\n\
exec \"${0%/*}/relkit-guard/relkit\" audit --commit --owner --message \"$1\" >/dev/null\n";

/// The guard's directory, beside the hooks.
pub const DIRECTORY: &str = "relkit-guard";
/// The copy of the wrapper the hooks run.
pub const WRAPPER: &str = "relkit";
/// The copy of the pin the wrapper copy reads.
pub const PIN: &str = "relkit.pin";
/// The record of the reviewed copies and inputs.
pub const RECORD: &str = "guard.toml";

/// The wrapper scripts a tree on the pin layout carries; both are guarded inputs.
pub const SH_WRAPPER_PATH: &str = ".github/relkit";
pub const PS1_WRAPPER_PATH: &str = ".github/relkit.ps1";

/// The word a set holds for an optional input the reviewed tree did not have.
pub const ABSENT: &str = "absent";

/// The record `guard.toml`, format 1.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    format: i64,
    template: i64,
    wrapper: String,
    pin: String,
    #[serde(default)]
    accepted: BTreeMap<String, Vec<String>>,
    /// The digests trees on the zipapp layout are judged by. Validated, not used yet:
    /// such a tree is judged by the parent module.
    #[serde(default)]
    legacy: BTreeMap<String, Vec<String>>,
}

/// Whether the tree at `root` is on the pin layout, so the native guard judges it; any
/// answer but "not found" about the pin is refused by the file's name.
pub fn applies(root: &Path) -> Result<bool, String> {
    pin::layout(root)
        .map(|layout| layout == Layout::Pin)
        .map_err(|fault| format!("owner pre-push guard cannot be verified: {fault}"))
}

/// The hook paths of one repository, from one Git process.
struct Located {
    /// `<common>/hooks`, where the guard is installed.
    hooks: PathBuf,
    /// The pre-push and commit-msg hooks Git actually runs, which `core.hooksPath` moves.
    pre_push: PathBuf,
    commit_msg: PathBuf,
}

fn locate(root: &Path) -> Result<Located, String> {
    let printed = git_output(
        root,
        &[
            "rev-parse",
            "--git-common-dir",
            "--git-path",
            "hooks/pre-push",
            "--git-path",
            "hooks/commit-msg",
        ],
        "Git hook path is unavailable",
    )?;
    let lines: Vec<&str> = printed.lines().collect();
    let [common, pre_push, commit_msg] = lines[..] else {
        return Err(format!(
            "Git hook path is unavailable: git rev-parse printed {} line(s), not 3",
            lines.len()
        ));
    };
    let resolve = |path: &str| owner::resolve(&root.join(path));
    Ok(Located {
        hooks: resolve(common).join("hooks"),
        pre_push: resolve(pre_push),
        commit_msg: resolve(commit_msg),
    })
}

/// Why the native pre-push guard does not protect publication, or `None`.
pub fn problem(root: &Path, config: Result<&Config, &str>) -> Option<String> {
    match locate(root) {
        Ok(located) => pre_push_problem(root, config, &located),
        Err(error) => Some(format!("owner pre-push guard cannot be verified: {error}")),
    }
}

/// The pre-push failure and the commit warning of the native guard, from one lookup.
pub fn check(root: &Path, config: Result<&Config, &str>) -> (Option<String>, Option<String>) {
    match locate(root) {
        Ok(located) => (
            pre_push_problem(root, config, &located),
            commit_problem(&located),
        ),
        Err(error) => (
            Some(format!("owner pre-push guard cannot be verified: {error}")),
            Some(format!("owner commit guard cannot be verified: {error}")),
        ),
    }
}

fn pre_push_problem(
    root: &Path,
    config: Result<&Config, &str>,
    located: &Located,
) -> Option<String> {
    let path = located.hooks.join("pre-push");
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Some(format!(
                "owner pre-push guard is not installed at {}; run `relkit protect install`",
                path.display()
            ));
        }
        Err(error) => {
            return Some(format!(
                "owner pre-push guard cannot be read at {}: {error}",
                path.display()
            ));
        }
    };
    if bytes != PRE_PUSH.as_bytes() {
        return Some(format!(
            "owner pre-push guard has drifted: {path}; pre-push hook {path} is not the \
             native release-kit guard a tree on the pin layout needs; review it, then run \
             `relkit protect install`",
            path = path.display()
        ));
    }
    if !executable(&path) {
        return Some(format!(
            "owner pre-push guard is not executable: {}; run `relkit protect install`",
            path.display()
        ));
    }
    if !same_path(&located.pre_push, &path)
        && let Some(problem) =
            dispatcher_problem(&located.pre_push, "pre-push", COMPATIBLE_DISPATCHER_MARKER)
    {
        return Some(problem);
    }
    let guard = located.hooks.join(DIRECTORY);
    let record = match reviewed(&guard) {
        Ok(record) => record,
        Err(error) => return Some(format!("owner pre-push guard {error}")),
    };
    let config = match config {
        Ok(config) => config,
        Err(error) => return Some(format!("owner pre-push guard cannot be verified: {error}")),
    };
    let changes = input_changes(root, config, &record);
    if changes.is_empty() {
        return None;
    }
    Some(format!(
        "owner pre-push guard has drifted: {}\n  {}\nReview these exact inputs and obtain any \
         project-required hook permission; then run `relkit update --refresh-guard` (or \
         `relkit protect install`).",
        guard.join(RECORD).display(),
        changes.join("\n  ")
    ))
}

/// Why commits are not being checked against the owner policy, or `None`. As with the
/// zipapp layout, an adopter's own commit-msg hook that runs `audit --commit` is
/// accepted.
fn commit_problem(located: &Located) -> Option<String> {
    let path = located.hooks.join("commit-msg");
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Some(format!(
                "owner commit guard is not installed at {}; run `relkit protect install`",
                path.display()
            ));
        }
        Err(error) => {
            return Some(format!(
                "owner commit guard cannot be read at {}: {error}",
                path.display()
            ));
        }
    };
    let text = String::from_utf8_lossy(&bytes);
    if text.contains(COMMIT_MARKER) {
        if bytes != COMMIT_MSG.as_bytes() {
            return Some(format!(
                "owner commit guard has drifted: {}; run `relkit protect install`",
                path.display()
            ));
        }
        if let Err(error) = reviewed(&located.hooks.join(DIRECTORY)) {
            return Some(format!("owner commit guard {error}"));
        }
    } else if !text.contains("audit --commit") {
        return Some(format!(
            "commit-msg hook {} does not run `relkit audit --commit`; commits are not checked \
             against the owner policy",
            path.display()
        ));
    }
    if !executable(&path) {
        return Some(format!(
            "owner commit guard is not executable: {}; run `relkit protect install`",
            path.display()
        ));
    }
    if same_path(&located.commit_msg, &path) {
        return None;
    }
    dispatcher_problem(&located.commit_msg, "commit-msg", COMMIT_DISPATCHER_MARKER).map(|problem| {
        format!(
            "{problem}; Git may never run the commit guard at {}",
            path.display()
        )
    })
}

/// The record in `guard`, once both copies are the ones it names; otherwise what is
/// wrong, worded to follow "owner pre-push guard" or "owner commit guard".
fn reviewed(guard: &Path) -> Result<Record, String> {
    let path = guard.join(RECORD);
    let text = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Err(format!(
                "has no record at {}; run `relkit protect install`",
                path.display()
            ));
        }
        Err(error) => {
            return Err(format!(
                "record cannot be read at {}: {error}",
                path.display()
            ));
        }
    };
    let record = parse(&text).map_err(|error| {
        format!(
            "record {} is invalid: {error}; run `relkit protect install`",
            path.display()
        )
    })?;
    for (name, digest) in [(WRAPPER, &record.wrapper), (PIN, &record.pin)] {
        let copy = guard.join(name);
        let observed = match std::fs::read(&copy) {
            Ok(bytes) => hex_digest(&bytes),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Err(format!(
                    "runs {}, which is missing; run `relkit protect install`",
                    copy.display()
                ));
            }
            Err(error) => {
                return Err(format!(
                    "copy cannot be read at {}: {error}",
                    copy.display()
                ));
            }
        };
        if observed != *digest {
            return Err(format!(
                "copy has drifted: {} has SHA-256 {observed}, and the record names {digest}; \
                 review it, then run `relkit protect install`",
                copy.display()
            ));
        }
    }
    Ok(record)
}

/// The record from the bytes of `guard.toml`, or why it is not one of format 1.
fn parse(bytes: &[u8]) -> Result<Record, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "it is not UTF-8".to_owned())?;
    let record: Record = toml::from_str(text).map_err(|error| error.message().to_owned())?;
    if record.format != 1 {
        return Err(format!("format {} is not format 1", record.format));
    }
    if record.template != 1 {
        return Err(format!("template {} is not template 1", record.template));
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

fn is_digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// The inputs the native guard checks: the policy, the secret policy, the release
/// workflow when there is one, and in place of the zipapp the pin and both wrappers,
/// which CI and the maintainer run.
pub fn guarded_inputs(config: &Config) -> Vec<String> {
    let mut relatives = vec![
        CONFIG_NAME.to_owned(),
        config.exposure.betterleaks_config.clone(),
    ];
    // A local publisher has no workflow, and an empty name would name the root.
    if let Some(release) = &config.release
        && !release.workflow.is_empty()
    {
        relatives.push(release.workflow.clone());
    }
    relatives.extend([pin::PIN_PATH, SH_WRAPPER_PATH, PS1_WRAPPER_PATH].map(str::to_owned));
    let mut unique = Vec::new();
    for relative in relatives {
        if !unique.contains(&relative) {
            unique.push(relative);
        }
    }
    unique
}

/// One line per guarded input whose state is not in its reviewed set, by name. Only an
/// input that is not found is absent, and only the secret policy may be; any other
/// answer about an input refuses it with the error.
fn input_changes(root: &Path, config: &Config, record: &Record) -> Vec<String> {
    let mut changes = Vec::new();
    for relative in guarded_inputs(config) {
        let optional = relative == config.exposure.betterleaks_config;
        let observed = match std::fs::read(repository_path(root, &relative)) {
            Ok(bytes) => hex_digest(&bytes),
            Err(error) if error.kind() == ErrorKind::NotFound && optional => ABSENT.to_owned(),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                changes.push(format!("{relative}: missing from the tree"));
                continue;
            }
            Err(error) => {
                changes.push(format!("{relative}: cannot be examined: {error}"));
                continue;
            }
        };
        match record.accepted.get(&relative) {
            None => changes.push(format!(
                "{relative}: current {observed}; the record has no set for it"
            )),
            Some(set) if set.contains(&observed) => {}
            Some(set) => changes.push(format!(
                "{relative}: current {observed} is not among the {} reviewed",
                set.len()
            )),
        }
    }
    changes
}

#[cfg(test)]
mod tests;
