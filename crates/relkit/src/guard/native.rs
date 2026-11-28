//! The native guard: hooks that start no Python and run the reviewed copy of the
//! wrapper kept in `hooks/relkit-guard/` of the common Git directory, beside the record
//! of the inputs the owner reviewed.
//!
//! `relkit-guard/` holds:
//!
//! - `relkit`, a copy of the sh wrapper, which reads the pin beside it;
//! - `relkit.pin`, a copy of the reviewed pin, so the copy runs the reviewed build;
//! - `guard.toml`, the record ([`record`]): the digests of both copies and, for each
//!   guarded input, the set of digests the owner reviewed, every live worktree's.
//!
//! It judges a tree on the pin layout, and a tree on the zipapp layout once the hooks
//! are native (a branch from before the move): that tree's zipapp is checked against
//! `[legacy]` in place of the pin and the wrappers. A tree on neither layout is not set
//! up for release-kit, and the native guard refuses it. Everything here is read in this
//! process; the parent module asks Git once for the hook paths.

use std::io::ErrorKind;
use std::path::Path;

use super::record::{self, Record, Section, State};
use super::{
    COMMIT_DISPATCHER_MARKER, COMMIT_MARKER, COMPATIBLE_DISPATCHER_MARKER, Located,
    commit_hook_content, dispatcher_problem, executable, hex_digest, same_path, universal_newlines,
    zipapp_template,
};
use crate::config::Config;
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

/// The command that writes the native guard in a tree on the pin layout.
const INSTALL: &str = "`.github/relkit protect install`";

/// Why the native pre-push guard does not protect publication from the tree at `root`
/// on `layout`, or `None`. `hook` is what reading the repository's pre-push hook
/// answered: the parent module sends here a tree on the pin layout whatever its hook,
/// and any tree whose hook is the native one.
pub(super) fn pre_push_problem(
    root: &Path,
    config: Result<&Config, &str>,
    located: &Located,
    layout: Layout,
    hook: &std::io::Result<Vec<u8>>,
) -> Option<String> {
    let path = &located.pre_push;
    let bytes = match hook {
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
        // Only a tree on the pin layout comes here with another hook.
        if zipapp_template(bytes) {
            return Some(format!(
                "owner pre-push guard has drifted: {}; the hook is the zipapp guard, which runs \
                 {}, and this tree is on the pin layout; review it, then run {INSTALL}",
                path.display(),
                pin::ZIPAPP_PATH
            ));
        }
        return Some(format!(
            "owner pre-push guard has drifted: {path}; pre-push hook {path} is not the \
             native release-kit guard a tree on the pin layout needs; review it, then run \
             `relkit protect install`",
            path = path.display()
        ));
    }
    if layout == Layout::Neither {
        return Some(format!(
            "owner pre-push guard cannot judge this tree: {} has neither {} nor {}, so it is \
             not set up for release-kit; check out a branch that has the pin",
            root.display(),
            pin::PIN_PATH,
            pin::ZIPAPP_PATH
        ));
    }
    if !executable(path) {
        return Some(format!(
            "owner pre-push guard is not executable: {}; run `relkit protect install`",
            path.display()
        ));
    }
    if !same_path(&located.effective_pre_push, path)
        && let Some(problem) = dispatcher_problem(
            &located.effective_pre_push,
            "pre-push",
            COMPATIBLE_DISPATCHER_MARKER,
        )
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
    let changes = input_changes(root, config, &record, layout);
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
/// zipapp guard, an adopter's own commit-msg hook that runs `audit --commit` is
/// accepted. The parent module sends here a tree on the pin layout whatever its hook,
/// and any tree whose commit-msg hook is the native one.
pub(super) fn commit_problem(
    located: &Located,
    layout: Layout,
    hook: &std::io::Result<Vec<u8>>,
) -> Option<String> {
    let path = &located.commit_msg;
    let bytes = match hook {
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
    let text = String::from_utf8_lossy(bytes);
    if text.contains(COMMIT_MARKER) {
        if bytes != COMMIT_MSG.as_bytes() {
            if layout == Layout::Pin && universal_newlines(&text) == commit_hook_content() {
                return Some(format!(
                    "owner commit guard has drifted: {}; the hook is the zipapp guard, and this \
                     tree is on the pin layout; run {INSTALL}",
                    path.display()
                ));
            }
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
    if !executable(path) {
        return Some(format!(
            "owner commit guard is not executable: {}; run `relkit protect install`",
            path.display()
        ));
    }
    if same_path(&located.effective_commit_msg, path) {
        return None;
    }
    dispatcher_problem(
        &located.effective_commit_msg,
        "commit-msg",
        COMMIT_DISPATCHER_MARKER,
    )
    .map(|problem| {
        format!(
            "{problem}; Git may never run the commit guard at {}",
            path.display()
        )
    })
}

/// The record in `guard`, once both copies are the ones it names; otherwise what is
/// wrong, worded to follow "owner pre-push guard" or "owner commit guard".
pub fn reviewed(guard: &Path) -> Result<Record, String> {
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
    let record = record::parse(&text).map_err(|error| {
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

/// One line per guarded input whose state is not in its reviewed set, by name. Only an
/// input that is not found is absent, and only the secret policy may be; any other
/// answer about an input refuses it with the error.
fn input_changes(root: &Path, config: &Config, record: &Record, layout: Layout) -> Vec<String> {
    let mut changes = Vec::new();
    for (input, state) in record::observe(root, config, layout) {
        let relative = &input.path;
        let observed = match state {
            State::Entry(entry) => entry,
            State::Missing => {
                changes.push(format!("{relative}: missing from the tree"));
                continue;
            }
            State::Unexaminable(error) => {
                changes.push(format!("{relative}: cannot be examined: {error}"));
                continue;
            }
        };
        match record.set(input.section, relative) {
            None => changes.push(format!(
                "{relative}: current {observed}; the record has no set for it{}",
                match input.section {
                    Section::Accepted => "",
                    Section::Legacy => " in [legacy]",
                }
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
