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

use super::record::{self, Input, Record, Section, State};
use super::{
    COMMIT_DISPATCHER_MARKER, COMMIT_MARKER, COMPATIBLE_DISPATCHER_MARKER, Located, MARKER,
    commit_hook_content, commit_not_executable, dispatcher_problem, executable, hex_digest,
    same_path, universal_newlines, zipapp_template,
};
use crate::config::{self, CONFIG_NAME, Config};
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

/// The code of the warning that a commit changes an input the pre-push guard pins.
pub const GUARDED_INPUT_CHANGED: &str = "guarded_input_changed";

/// The command that writes the native guard in a tree on the pin layout.
const INSTALL: &str = "`.github/relkit protect install`";

/// The command that re-pins the native guard for a tree on the zipapp layout, where
/// `relkit update --refresh-guard` and `relkit protect install` refuse and the zipapp's
/// own commands would write the zipapp guard over the native one of every worktree. Run
/// in a tree on the pin layout, it re-reads every live worktree, that tree among them.
pub const REFRESH_ON_PIN: &str = "`relkit update --refresh-guard` in a worktree on the pin layout";

/// The command a tree on `layout` that the native guard judges re-pins it with.
fn refresh(layout: Layout) -> &'static str {
    match layout {
        Layout::Zipapp => REFRESH_ON_PIN,
        Layout::Pin | Layout::Neither => "`relkit update --refresh-guard`",
    }
}

/// The command that rewrites a missing or damaged piece of the native guard (a hook, a
/// copy, the record) for a tree on the zipapp layout, where `relkit protect install`
/// refuses. Run in a tree on the pin layout, it writes every piece, records every live
/// worktree, that tree among them, and keeps the moved trees' zipapps in `[legacy]`.
pub const INSTALL_ON_PIN: &str = "`relkit protect install` in a worktree on the pin layout";

/// The installation named in a tree on neither layout, where `relkit protect install`
/// refuses: this tree reaches the pin layout once a branch that has the pin is checked
/// out, and another worktree may be on it already.
pub const INSTALL_FROM_NEITHER: &str = "`relkit protect install` in a worktree on the pin \
                                        layout, such as this one once a branch that has the \
                                        pin is checked out";

/// The command a tree on `layout` that the native guard judges rewrites a missing or
/// damaged piece of that guard with.
pub(super) fn reinstall(layout: Layout) -> &'static str {
    match layout {
        Layout::Zipapp => INSTALL_ON_PIN,
        Layout::Neither => INSTALL_FROM_NEITHER,
        Layout::Pin => "`relkit protect install`",
    }
}

/// The command that pins relkit in a tree on neither layout and installs the guard.
pub const INIT: &str = "`relkit update --init`";

/// Why the tree at `root`, on neither layout, is not one release-kit can judge, install
/// or update.
pub fn not_set_up(root: &Path) -> String {
    format!(
        "{} has neither {} nor {}, so it is not set up for release-kit",
        root.display(),
        pin::PIN_PATH,
        pin::ZIPAPP_PATH
    )
}

/// Whether the hook at `path` is the native guard's pre-push hook, byte for byte. A hook
/// that cannot be read is not.
pub fn is_pre_push(path: &Path) -> bool {
    std::fs::read(path).is_ok_and(|bytes| bytes == PRE_PUSH.as_bytes())
}

/// Whether the native guard is the one installed in the repository whose hooks `located`
/// names, `hook` being what reading its pre-push hook answered: the hook is the native
/// guard's, or the guard's record is there and parses while the hook is missing, as when
/// the hook alone was deleted, or is neither guard's, as when another script replaced it.
/// A record that does not parse, or that cannot be read, says nothing of which guard wrote
/// it, and an intact zipapp guard template is the zipapp guard whatever record lies beside
/// it: neither counts.
pub(super) fn installed(located: &Located, hook: &std::io::Result<Vec<u8>>) -> bool {
    let recorded = || {
        std::fs::read(located.hooks.join(DIRECTORY).join(RECORD))
            .is_ok_and(|bytes| record::parse(&bytes).is_ok())
    };
    match hook {
        Ok(bytes) if bytes == PRE_PUSH.as_bytes() => true,
        Ok(bytes) => !zipapp_template(bytes) && recorded(),
        Err(error) if error.kind() == ErrorKind::NotFound => recorded(),
        Err(_) => false,
    }
}

/// What is missing or damaged of the native guard installed in the repository whose hooks
/// `located` names ([`installed`]), worded to follow "the native guard", with the command
/// that writes it again for a tree on `layout` ([`reinstall`]); `None` when it is whole.
/// `hook` is what reading the pre-push hook answered.
pub(super) fn damage(
    located: &Located,
    layout: Layout,
    hook: &std::io::Result<Vec<u8>>,
) -> Option<String> {
    match hook {
        Err(_) => Some(format!(
            "has no pre-push hook at {}; run {}",
            located.pre_push.display(),
            reinstall(layout)
        )),
        Ok(bytes) if bytes != PRE_PUSH.as_bytes() => Some(format!(
            "has another pre-push hook at {}, neither its own nor an intact zipapp guard \
             template; {}",
            located.pre_push.display(),
            replace_hook(bytes, reinstall(layout))
        )),
        Ok(_) => reviewed(&located.hooks.join(DIRECTORY), layout).err(),
    }
}

/// What to do with `bytes`, a pre-push hook in the place of the guard's that is not that
/// guard's, before `install` writes the guard: an installation writes its hook over one
/// release-kit wrote, and refuses to replace one it did not, which has to be moved aside
/// first ([`super::install::foreign`]); the zipapp's installation judges a hook the same
/// way.
pub(super) fn replace_hook(bytes: &[u8], install: &str) -> String {
    if super::install::foreign(bytes, MARKER, PRE_PUSH) {
        return format!(
            "release-kit did not write it, so the installation refuses to replace it: move it \
             aside or fold its checks into a compatible dispatcher, then run {install}"
        );
    }
    format!("review it, then run {install}")
}

/// Why the native pre-push guard does not protect publication from the tree at `root`
/// on `layout`, or `None`. `hook` is what reading the repository's pre-push hook
/// answered: the parent module sends here a tree on the pin layout whatever its hook,
/// and any tree under the native guard ([`installed`]).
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
                "owner pre-push guard is not installed at {}; run {}",
                path.display(),
                reinstall(layout)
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
        // A tree on the pin layout comes here with any other hook, a tree on the zipapp
        // layout only with a hook that is neither guard's, beside the native guard's record.
        if layout != Layout::Pin {
            return Some(format!(
                "owner pre-push guard has drifted: {path}; pre-push hook {path} is neither the \
                 native release-kit guard nor an intact zipapp guard template, and the native \
                 guard's record is beside it; {}",
                replace_hook(bytes, reinstall(layout)),
                path = path.display()
            ));
        }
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
             native release-kit guard a tree on the pin layout needs; {}",
            replace_hook(bytes, reinstall(layout)),
            path = path.display()
        ));
    }
    if layout == Layout::Neither {
        return Some(format!(
            "owner pre-push guard cannot judge this tree: {}; check out a branch that has \
             the pin",
            not_set_up(root)
        ));
    }
    if !executable(path) {
        return Some(format!(
            "owner pre-push guard is not executable: {}; run {}",
            path.display(),
            reinstall(layout)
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
    let record = match reviewed(&guard, layout) {
        Ok(record) => record,
        Err(error) => return Some(format!("owner pre-push guard {error}")),
    };
    let config = match config {
        Ok(config) => config,
        Err(error) => return Some(format!("owner pre-push guard cannot be verified: {error}")),
    };
    let changes = input_changes(&record, record::observe(root, config, layout));
    if changes.is_empty() {
        return None;
    }
    let lines: Vec<String> = changes
        .iter()
        .map(|drift| format!("{}: {}", drift.input, drift.detail))
        .collect();
    let remedy = match layout {
        Layout::Zipapp => format!("{REFRESH_ON_PIN}, which re-pins them too"),
        Layout::Pin | Layout::Neither => {
            "`relkit update --refresh-guard` (or `relkit protect install`)".to_owned()
        }
    };
    Some(format!(
        "owner pre-push guard has drifted: {}\n  {}\nReview these exact inputs and obtain any \
         project-required hook permission; then run {remedy}.",
        guard.join(RECORD).display(),
        lines.join("\n  ")
    ))
}

/// The warnings a commit gets for the guarded inputs among `touched`, the paths it adds,
/// changes, deletes or renames: each such input of the tree at `root` that the native
/// pre-push guard will find outside its reviewed set, by name, with the message. The
/// pre-push guard judges the inputs as the tree holds them, so the commit learns now
/// what the push would refuse, and a change the guard already accepts, as after `relkit
/// update`, gets no warning.
///
/// Nothing here fails the commit: a tree the native guard does not judge, a policy that
/// does not load, or a record that is missing or cannot be read gives no warning, and
/// the pre-push guard reports it. Two removals are named all the same. relkit.toml is a
/// required input of every tree. The pin, or the zipapp of a branch from before the
/// move, is the file that puts the tree on its layout: without it the tree is on neither,
/// which the native guard refuses. A commit that touches no guarded input reads only
/// `relkit.toml` and starts no Git process.
pub fn commit_warnings(root: &Path, touched: &[String]) -> Vec<(String, String)> {
    if touched.is_empty() {
        return Vec::new();
    }
    let Ok(layout) = pin::layout(root) else {
        return Vec::new();
    };
    let missing = |input: &str| Drift {
        input: input.to_owned(),
        detail: "missing from the tree".to_owned(),
        missing: true,
    };
    let drifts = if layout == Layout::Neither {
        let gone: Vec<Drift> = [pin::PIN_PATH, pin::ZIPAPP_PATH]
            .into_iter()
            .filter(|input| touched.iter().any(|path| path == input))
            .map(missing)
            .collect();
        if gone.is_empty() || native_record(root, layout).is_none() {
            return Vec::new();
        }
        gone
    } else {
        // Without its policy the tree's guarded inputs cannot be named, but relkit.toml
        // is one of them in every tree: a commit that removes it is told so by name.
        let (loaded, guarded) = match config::load(root) {
            Ok(config) => (
                true,
                record::touched(record::inputs(&config, layout), touched),
            ),
            Err(_) => (false, Vec::new()),
        };
        let policy_gone = !loaded
            && touched.iter().any(|path| path == CONFIG_NAME)
            && matches!(
                record::classify(std::fs::read(root.join(CONFIG_NAME)), false),
                State::Missing
            );
        if guarded.is_empty() && !policy_gone {
            return Vec::new();
        }
        let Some(record) = native_record(root, layout) else {
            return Vec::new();
        };
        if policy_gone {
            // The pre-push guard cannot even be verified without it, and no refresh can
            // record a required input as absent.
            vec![missing(CONFIG_NAME)]
        } else {
            input_changes(&record, record::observe_each(root, guarded))
        }
    };
    drifts
        .into_iter()
        .map(|drift| {
            let message = commit_warning(&drift, layout);
            (drift.input, message)
        })
        .collect()
}

/// The record of the native guard that judges the tree at `root` on `layout`, or `None`
/// when the native guard does not judge it or its record cannot be read. A tree off the
/// pin layout is the native guard's here only under its hook: without that hook no push
/// runs the guard the warning speaks for.
fn native_record(root: &Path, layout: Layout) -> Option<Record> {
    let located = Located::find(root).ok()?;
    if layout != Layout::Pin && !is_pre_push(&located.pre_push) {
        return None;
    }
    let bytes = std::fs::read(located.hooks.join(DIRECTORY).join(RECORD)).ok()?;
    record::parse(&bytes).ok()
}

/// What a commit is told of one guarded input it changes that the pre-push guard will
/// find outside its reviewed set. A refresh records a changed input, and the absence of
/// an optional one, so the push will need it. A required input that is gone cannot be
/// recorded at all: the push stays refused until the file is back. A tree on `layout` is
/// sent to the refresh that works from it ([`refresh`]).
fn commit_warning(drift: &Drift, layout: Layout) -> String {
    let Drift {
        input,
        detail,
        missing,
    } = drift;
    if *missing {
        format!(
            "this commit changes {input}, which the owner pre-push guard pins: {detail}; it \
             is a required guarded input, so the push will be refused until {input} is \
             restored"
        )
    } else {
        format!(
            "this commit changes {input}, which the owner pre-push guard pins: {detail}; the \
             push will need {} once the change is reviewed",
            refresh(layout)
        )
    }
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
        if let Err(error) = reviewed(&located.hooks.join(DIRECTORY), layout) {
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
        return Some(commit_not_executable(
            path,
            !text.contains(COMMIT_MARKER),
            reinstall(layout),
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
/// wrong, worded to follow "owner pre-push guard" or "owner commit guard", with the
/// command that rewrites the guard for a tree on `layout` ([`reinstall`]).
pub fn reviewed(guard: &Path, layout: Layout) -> Result<Record, String> {
    let install = reinstall(layout);
    let path = guard.join(RECORD);
    let text = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Err(format!(
                "has no record at {}; run {install}",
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
            "record {} is invalid: {error}; run {install}",
            path.display()
        )
    })?;
    for (name, digest) in [(WRAPPER, &record.wrapper), (PIN, &record.pin)] {
        let copy = guard.join(name);
        let observed = match std::fs::read(&copy) {
            Ok(bytes) => hex_digest(&bytes),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Err(format!(
                    "runs {}, which is missing; run {install}",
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
                 review it, then run {install}",
                copy.display()
            ));
        }
    }
    Ok(record)
}

/// One guarded input whose state is not in its reviewed set.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Drift {
    input: String,
    /// What is wrong with it, as the guard names it.
    detail: String,
    /// A required input that is not found ([`State::Missing`]); an optional one that is
    /// not found is the absence its set may hold.
    missing: bool,
}

/// Each observed guarded input whose state is not in its reviewed set. Only an input
/// that is not found is absent, and only the secret policy may be; any other answer
/// about an input refuses it with the error.
fn input_changes(record: &Record, observed: Vec<(Input, State)>) -> Vec<Drift> {
    let mut changes = Vec::new();
    let mut push = |input: String, detail: String, missing: bool| {
        changes.push(Drift {
            input,
            detail,
            missing,
        });
    };
    for (input, state) in observed {
        let observed = match state {
            State::Entry(entry) => entry,
            State::Missing => {
                push(input.path, "missing from the tree".to_owned(), true);
                continue;
            }
            State::Unexaminable(error) => {
                push(input.path, format!("cannot be examined: {error}"), false);
                continue;
            }
        };
        let change = match record.set(input.section, &input.path) {
            None => format!(
                "current {observed}; the record has no set for it{}",
                match input.section {
                    Section::Accepted => "",
                    Section::Legacy => " in [legacy]",
                }
            ),
            Some(set) if set.contains(&observed) => continue,
            Some(set) => format!("current {observed} is not among the {} reviewed", set.len()),
        };
        push(input.path, change, false);
    }
    changes
}

#[cfg(test)]
mod tests;
