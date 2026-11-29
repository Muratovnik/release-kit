//! Read-only checks of the owner's managed guards, which `relkit audit --owner` adds.
//!
//! The pre-push guard pins the digest of every publication input the repository
//! controls, and Git must reach it: missing, drifted or unreachable, it fails the audit.
//! The commit guard is the early warning beside it, so its problems are a warning.
//! Nothing here installs or writes a hook.
//!
//! The guards on the owner's machines were written by the Python reference's `relkit
//! protect install`, so the expected bytes are exactly the ones it writes now:
//! [`hook_content`] and [`commit_hook_content`] are the one place they are made. Older
//! templates are not recognised.
//!
//! A tree on the pin layout (`.github/relkit.pin`), and any tree under the native hooks,
//! is judged by the native guard, [`native`], instead; [`verify`] tells which judges.

pub(crate) mod distribution;
pub mod install;
pub mod native;
pub mod record;

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::config::{CONFIG_NAME, Config};
use crate::git;
use crate::output::Report;
use crate::owner;
use crate::pin::{self, Layout};
use crate::process::Cancel;
use crate::text::pystr;

/// The line that marks a pre-push hook as the managed guard.
pub const MARKER: &str = "# managed by release-kit: owner publication guard v1";
/// The line of a `core.hooksPath` pre-push hook that runs the repository's own hook.
pub const COMPATIBLE_DISPATCHER_MARKER: &str = "# git-common-dir-hook-dispatcher: pre-push v1";
/// The projection the pre-push guard runs, a guarded input itself.
pub const PROJECTION_PATH: &str = ".github/relkit.pyz";
/// The line that marks a commit-msg hook as the managed commit guard.
pub const COMMIT_MARKER: &str = "# managed by release-kit: owner commit guard v1";
/// The line of a `core.hooksPath` commit-msg hook that runs the repository's own hook.
pub const COMMIT_DISPATCHER_MARKER: &str = "# git-common-dir-hook-dispatcher: commit-msg v1";
/// The release that added `audit --commit`, which the commit guard runs.
pub const COMMIT_AUDIT_VERSION: &str = "0.34.0";
/// The projection copy the commit guard runs, beside the hooks in the common Git
/// directory, so every branch and worktree is judged by the code the owner installed.
pub const COMMIT_COPY: &str = "relkit-commit-guard.pyz";
/// Pinned in place of a digest for an optional input that is not there.
const ABSENT: &str = "";
/// How long one Git lookup of a hook path may take.
const GIT_TIMEOUT: Duration = Duration::from_secs(30);

/// What `--sandbox` says instead of checking the guards.
pub const SANDBOX_NOTICE: &str = "sandbox: this checkout's pre-push and commit guards were not \
                                  checked; the verdict covers its content only";

/// What the guard checks of one audit found.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Checked {
    /// `--sandbox`: nothing was checked, and the audit says so.
    pub sandbox: bool,
    /// Why the pre-push guard fails the audit.
    pub failure: Option<String>,
    /// Why commits are not being checked against the owner policy.
    pub commit_warning: Option<String>,
}

/// The guard checks the arguments ask for: none without `--owner`, none but the notice
/// with `--sandbox`, otherwise both guards of the repository at `root`. `config` is the
/// policy whose inputs the pre-push guard pins, or why it did not load.
pub fn check(root: &Path, config: Result<&Config, &str>, owner: bool, sandbox: bool) -> Checked {
    if sandbox {
        return Checked {
            sandbox: true,
            ..Checked::default()
        };
    }
    if !owner {
        return Checked::default();
    }
    let verdict = verify(root, config);
    Checked {
        sandbox: false,
        failure: verdict.pre_push,
        commit_warning: verdict.commit,
    }
}

/// What the owner's guards of one repository answer for the tree at `root`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Verdict {
    /// Why the pre-push guard does not protect publication from this tree.
    pub pre_push: Option<String>,
    /// Why commits are not being checked against the owner policy.
    pub commit: Option<String>,
}

/// Judge both guards for the tree at `root`, the one check `audit --owner`,
/// `--staged --owner`, `--push --owner` and `protect check` share. `config` is the
/// policy whose inputs the pre-push guard pins, or why it did not load.
///
/// Each hook is judged by what it is and by the tree's layout: the native guard judges a
/// tree on the pin layout, whatever its hooks; in a tree on the zipapp layout it judges
/// the pre-push hook while it is the guard installed ([`native::installed`]), on neither
/// layout only its own pre-push hook or a missing one beside its record, and on both the
/// commit hook that is its own. The zipapp guard judges the rest. The check asks Git
/// once, for the hook paths, and reads everything else in this process.
pub fn verify(root: &Path, config: Result<&Config, &str>) -> Verdict {
    let layout = match pin::layout(root) {
        Ok(layout) => layout,
        Err(fault) => {
            return Verdict {
                pre_push: Some(format!("owner pre-push guard cannot be verified: {fault}")),
                commit: None,
            };
        }
    };
    let located = match Located::find(root) {
        Ok(located) => located,
        Err(error) => {
            return Verdict {
                pre_push: Some(format!("owner pre-push guard cannot be verified: {error}")),
                commit: Some(format!("owner commit guard cannot be verified: {error}")),
            };
        }
    };
    let pre_push = std::fs::read(&located.pre_push);
    let commit_msg = std::fs::read(&located.commit_msg);
    let native_hook = |read: &std::io::Result<Vec<u8>>, body: &str| {
        layout == Layout::Pin || read.as_ref().is_ok_and(|bytes| bytes == body.as_bytes())
    };
    // The native guard judges the pre-push hook under its own hook, and under its record
    // when that hook is gone or, in a tree on the zipapp layout, is neither guard's, so a
    // deleted or replaced hook is named with the installation that writes it again
    // ([`native::installed`]). In a tree on neither layout a hook that is there and is not
    // the native one stays the zipapp guard's, as in the reference.
    let native_pre_push = match (layout, &pre_push) {
        (Layout::Pin, _) => true,
        (Layout::Neither, Ok(bytes)) => bytes == native::PRE_PUSH.as_bytes(),
        _ => native::installed(&located, &pre_push),
    };
    // Under the native guard, its installation rewrites the commit hook, whichever guard
    // judges that hook.
    let install = if native_pre_push {
        native::reinstall(layout)
    } else {
        zipapp_install(layout)
    };
    Verdict {
        pre_push: if native_pre_push {
            native::pre_push_problem(root, config, &located, layout, &pre_push)
        } else {
            zipapp_problem(root, config, &located, layout, pre_push.ok())
        },
        commit: if native_hook(&commit_msg, native::COMMIT_MSG) {
            native::commit_problem(&located, layout, &commit_msg)
        } else {
            zipapp_commit_problem(&located, commit_msg, install)
        },
    }
}

/// The hook paths of one repository, from one Git process.
pub(crate) struct Located {
    /// `<common>/hooks`, where the guards are installed.
    hooks: PathBuf,
    /// The repository's own pre-push and commit-msg hooks there.
    pre_push: PathBuf,
    commit_msg: PathBuf,
    /// The hooks Git actually runs, which `core.hooksPath` moves.
    effective_pre_push: PathBuf,
    effective_commit_msg: PathBuf,
}

/// Whether the native guard is the one installed in the repository of the tree at `root`
/// ([`native::installed`]): then it judges a tree on the zipapp layout too ([`verify`]).
pub fn native_installed(root: &Path) -> bool {
    Located::find(root).is_ok_and(|located| located.native_installed())
}

/// What is missing or damaged of the native guard installed in the repository of the tree
/// at `root`, worded to follow "the native guard", with the installation that writes it
/// again for a tree on `layout`; `None` when the native guard is not the one installed or
/// is whole ([`native::damage`]).
pub fn native_damage(root: &Path, layout: Layout) -> Option<String> {
    Located::find(root).ok()?.native_damage(layout)
}

impl Located {
    /// Whether the native guard is the one installed ([`native::installed`]).
    fn native_installed(&self) -> bool {
        native::installed(self, &std::fs::read(&self.pre_push))
    }

    /// [`native_damage`] for these hooks.
    fn native_damage(&self, layout: Layout) -> Option<String> {
        let hook = std::fs::read(&self.pre_push);
        if !native::installed(self, &hook) {
            return None;
        }
        native::damage(self, layout, &hook)
    }

    fn find(root: &Path) -> Result<Located, String> {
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
        let hooks = owner::resolve(&root.join(common).join("hooks"));
        Ok(Located {
            pre_push: owner::resolve(&hooks.join("pre-push")),
            commit_msg: owner::resolve(&hooks.join("commit-msg")),
            effective_pre_push: owner::resolve(&root.join(pre_push)),
            effective_commit_msg: owner::resolve(&root.join(commit_msg)),
            hooks,
        })
    }
}

impl Checked {
    /// Join the findings to the audit after the scan, as the reference does: the
    /// pre-push problem among the failures, the notice and the commit warning as warnings
    /// and report lines.
    pub fn join(&self, failures: &mut Vec<String>, report: &mut Report, say: impl Fn(&str)) {
        if self.sandbox {
            report.data.insert("sandbox".into(), true.into());
            warn(report, "guards_not_checked", SANDBOX_NOTICE);
            say(&format!("relkit audit: {SANDBOX_NOTICE}"));
        }
        failures.extend(self.failure.iter().cloned());
        if let Some(warning) = &self.commit_warning {
            warn(report, "commit_guard", warning);
            say(&format!("relkit audit: {warning}"));
        }
    }
}

fn warn(report: &mut Report, code: &str, message: &str) {
    let mut warning = Map::new();
    warning.insert("code".into(), code.into());
    warning.insert("message".into(), message.into());
    report.warnings.push(Value::Object(warning));
}

/// Why the pre-push guard does not protect publication, or `None`. A policy that did
/// not load leaves an installed guard unverifiable, as the reference's `_guarded_digests`
/// does.
pub fn problem(root: &Path, config: Result<&Config, &str>) -> Option<String> {
    verify(root, config).pre_push
}

/// Why commits are not being checked against the owner policy, or `None`. The commit
/// guard pins nothing, so no policy is needed, and the pre-push half is dropped.
pub fn commit_guard_problem(root: &Path) -> Option<String> {
    verify(root, Err("no policy was loaded")).commit
}

/// The command that writes the zipapp guard's hooks again for a tree on `layout` that
/// the zipapp guard judges. This relkit writes only the native guard, and only in a tree
/// on the pin layout, so in a tree on the zipapp layout the zipapp's own installation
/// does it; a tree on neither layout has no zipapp, and the installation there is the
/// native one from a tree on the pin layout.
fn zipapp_install(layout: Layout) -> &'static str {
    match layout {
        Layout::Zipapp => ZIPAPP_INSTALL,
        Layout::Neither => native::INSTALL_FROM_NEITHER,
        Layout::Pin => "`relkit protect install`",
    }
}

/// The zipapp's own installation of its guard.
const ZIPAPP_INSTALL: &str = "`python .github/relkit.pyz protect install`";

/// Why the zipapp guard does not protect publication from the tree at `root` on
/// `layout`, the zipapp layout or neither, or `None`. `hook` holds the bytes of the
/// repository's pre-push hook, if they could be read.
fn zipapp_problem(
    root: &Path,
    config: Result<&Config, &str>,
    located: &Located,
    layout: Layout,
    hook: Option<Vec<u8>>,
) -> Option<String> {
    let path = &located.pre_push;
    let install = zipapp_install(layout);
    let Some(bytes) = hook else {
        return Some(format!(
            "owner pre-push guard is not installed at {}; run {install}",
            path.display()
        ));
    };
    let current = match config
        .map_err(str::to_owned)
        .and_then(|config| guarded_digests(root, config))
    {
        Ok(current) => current,
        Err(error) => return Some(format!("owner pre-push guard cannot be verified: {error}")),
    };
    // Bytes that are not UTF-8 are no template; the reference stops with a decoding error.
    let text = std::str::from_utf8(&bytes).ok().map(universal_newlines);
    if text.as_deref() != Some(hook_content(&current).as_str()) {
        let Some(recorded) = text.as_deref().and_then(recorded) else {
            return Some(format!(
                "owner pre-push guard has drifted: {path}; pre-push hook {path} is not an \
                 intact supported release-kit guard template; {}; manual owner review is \
                 required",
                native::replace_hook(&bytes, install),
                path = path.display()
            ));
        };
        let changes = digest_changes(&recorded, &current);
        if !changes.is_empty() {
            let refresh = match layout {
                Layout::Zipapp => {
                    "`python .github/relkit.pyz update --refresh-guard` (or `python \
                     .github/relkit.pyz protect install`)"
                }
                Layout::Pin | Layout::Neither => {
                    "`relkit update --refresh-guard` (or `relkit protect install`)"
                }
            };
            return Some(format!(
                "owner pre-push guard has drifted: {}\n  {}\nReview these exact inputs and \
                 obtain any project-required hook permission; then run {refresh}.",
                path.display(),
                changes.join("\n  ")
            ));
        }
        // The same pins in another order: the guard still enforces them.
    }
    if !executable(path) {
        return Some(format!(
            "owner pre-push guard is not executable: {}; run {install}",
            path.display()
        ));
    }
    let effective = &located.effective_pre_push;
    if same_path(effective, path) {
        return None;
    }
    dispatcher_problem(effective, "pre-push", COMPATIBLE_DISPATCHER_MARKER)
}

/// Why the zipapp commit guard does not check commits against the owner policy, or
/// `None`. An adopter's own commit-msg hook that runs `audit --commit` is accepted:
/// chaining the check into an existing hook is the documented alternative to the
/// managed guard. `hook` is what reading the repository's commit-msg hook answered, and
/// `install` the command that rewrites the hook: under the native pre-push hook, the
/// native guard's installation, otherwise the zipapp guard's ([`zipapp_install`]).
fn zipapp_commit_problem(
    located: &Located,
    hook: std::io::Result<Vec<u8>>,
    install: &str,
) -> Option<String> {
    let (effective, path) = (&located.effective_commit_msg, &located.commit_msg);
    let text = match hook {
        Ok(bytes) => universal_newlines(&String::from_utf8_lossy(&bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Some(format!(
                "owner commit guard is not installed at {}; run {install}",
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
    if text.contains(COMMIT_MARKER) {
        if text != commit_hook_content() {
            return Some(format!(
                "owner commit guard has drifted: {}; run {install}",
                path.display()
            ));
        }
        let copy = path.with_file_name(COMMIT_COPY);
        let Ok(payload) = std::fs::read(&copy) else {
            return Some(format!(
                "owner commit guard runs {}, which is missing; run {install}",
                copy.display()
            ));
        };
        if let Some(version) = distribution::version(&payload)
            && distribution::older(&version, COMMIT_AUDIT_VERSION)
        {
            return Some(format!(
                "owner commit guard runs release-kit {version}, which has no `audit --commit`; \
                 run {install}"
            ));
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
            install,
        ));
    }
    if same_path(effective, path) {
        return None;
    }
    dispatcher_problem(effective, "commit-msg", COMMIT_DISPATCHER_MARKER).map(|problem| {
        format!(
            "{problem}; Git may never run the commit guard at {}",
            path.display()
        )
    })
}

/// Why the commit-msg hook at `path`, which is not executable, does not check commits.
/// The guard's own hook is written again by `install`. The repository's own hook (`own`),
/// which runs `audit --commit`, the installation leaves as it is, so the text names the
/// command that makes it executable.
fn commit_not_executable(path: &Path, own: bool, install: &str) -> String {
    if own {
        return format!(
            "owner commit guard is not executable: {path}; it is the repository's own \
             commit-msg hook, which `relkit protect install` leaves as it is, so make it \
             executable with `chmod +x {word}`",
            path = path.display(),
            word = shell_word(&path.display().to_string())
        );
    }
    format!(
        "owner commit guard is not executable: {}; run {install}",
        path.display()
    )
}

/// `text` as one word of a POSIX shell command: as it is when it holds only characters no
/// shell reads specially, otherwise in single quotes.
fn shell_word(text: &str) -> String {
    let plain = !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+:@%,=".contains(c));
    if plain {
        text.to_owned()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}

/// The repository files the guard pins before it runs repository-controlled code: the
/// policy, the projection, the secret policy and the tag workflow, which publishes.
pub fn guarded_inputs(config: &Config) -> Vec<String> {
    let mut relatives = vec![
        CONFIG_NAME.to_owned(),
        PROJECTION_PATH.to_owned(),
        config.exposure.betterleaks_config.clone(),
    ];
    // A local publisher has no workflow, and an empty name would pin the root.
    if let Some(release) = &config.release
        && !release.workflow.is_empty()
    {
        relatives.push(release.workflow.clone());
    }
    let mut unique = Vec::new();
    for relative in relatives {
        if !unique.contains(&relative) {
            unique.push(relative);
        }
    }
    unique
}

/// Guarded inputs that may be absent: without a secret policy the engine default applies.
fn optional(config: &Config, relative: &str) -> bool {
    relative == config.exposure.betterleaks_config
}

/// The current digest of every guarded input, in the order the guard pins them.
fn guarded_digests(root: &Path, config: &Config) -> Result<Vec<(String, String)>, String> {
    let mut digests = Vec::new();
    for relative in guarded_inputs(config) {
        let path = repository_path(root, &relative);
        if optional(config, &relative) && std::fs::symlink_metadata(&path).is_err() {
            digests.push((relative, ABSENT.to_owned()));
            continue;
        }
        if !path.is_file() {
            return Err(format!(
                "guarded publication input is unavailable: {}; create it or change the \
                 relkit.toml setting that names {relative}",
                path.display()
            ));
        }
        let bytes = std::fs::read(&path).map_err(|_| {
            format!(
                "guarded publication input could not be read: {}",
                path.display()
            )
        })?;
        digests.push((relative, hex_digest(&bytes)));
    }
    Ok(digests)
}

fn hex_digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A repository-relative path below `root`, written with the platform's separator.
fn repository_path(root: &Path, relative: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for part in relative
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
    {
        path.push(part);
    }
    path
}

/// `pinned -> current` for each guarded input whose digest differs, by name.
fn digest_changes(recorded: &[(String, String)], current: &[(String, String)]) -> Vec<String> {
    let find = |pins: &[(String, String)], name: &str| {
        pins.iter()
            .find(|(path, _)| path == name)
            .map(|(_, digest)| digest.clone())
    };
    let mut names: Vec<&String> = recorded
        .iter()
        .chain(current)
        .map(|(path, _)| path)
        .collect();
    names.sort();
    names.dedup();
    names
        .into_iter()
        .filter_map(|name| {
            let (pinned, now) = (find(recorded, name), find(current, name));
            (pinned != now).then(|| {
                format!(
                    "{name}: pinned {} -> current {}",
                    shown(pinned.as_deref(), "<not pinned>"),
                    shown(now.as_deref(), "<not guarded>")
                )
            })
        })
        .collect()
}

fn shown<'a>(digest: Option<&'a str>, missing: &'a str) -> &'a str {
    match digest {
        None => missing,
        Some("") => "<absent>",
        Some(digest) => digest,
    }
}

/// The pre-push guard `relkit protect install` writes for these pins: the one place the
/// expected bytes of the guard are made.
pub fn hook_content(pins: &[(String, String)]) -> String {
    pre_push_hook(&pins_repr(pins))
}

/// Python's `repr` of the pins as a `dict[str, str]`, which the guard embeds.
fn pins_repr(pins: &[(String, String)]) -> String {
    let items: Vec<String> = pins
        .iter()
        .map(|(path, digest)| format!("{}: {}", pystr::repr(path), pystr::repr(digest)))
        .collect();
    format!("{{{}}}", items.join(", "))
}

/// `python`, `python3` or `py`, the first that runs: a Windows Store alias is not an
/// interpreter, and a shell error would name neither release-kit nor the runtime.
const INTERPRETER_PROBE: &str = concat!(
    "relkit_python=\n",
    "for relkit_candidate in python python3 py; do\n",
    "  if command -v \"$relkit_candidate\" >/dev/null 2>&1 &&",
    " \"$relkit_candidate\" -c \"\" >/dev/null 2>&1; then\n",
    "    relkit_python=$relkit_candidate\n",
    "    break\n",
    "  fi\n",
    "done\n",
    "if [ -z \"$relkit_python\" ]; then\n",
    "  echo \"release-kit guard needs a working python, python3 or py on PATH\" >&2\n",
    "  exit 2\n",
    "fi\n",
);

/// The verification the guard runs before the projection: every pinned input must
/// still have its digest.
const HOOK_BODY_HEAD: &str = concat!(
    "import hashlib\n",
    "import pathlib\n",
    "import sys\n",
    "\n",
    "root = pathlib.Path(sys.argv[1])\n",
    "expected = ",
);

const HOOK_BODY_TAIL: &str = concat!(
    "\n",
    "for relative, digest in expected.items():\n",
    "    path = root / relative\n",
    "    try:\n",
    "        observed = hashlib.sha256(path.read_bytes()).hexdigest()\n",
    "    except OSError:\n",
    "        observed = \"\"\n",
    "    if observed != digest:\n",
    "        print(\n",
    "            f\"release-kit guarded input changed: {relative}; \"\n",
    "            \"review it and run `relkit protect install`\",\n",
    "            file=sys.stderr,\n",
    "        )\n",
    "        raise SystemExit(2)\n",
);

/// The current template: only what the push publishes, from the refs Git writes to the
/// hook's standard input and the remote it names first.
fn pre_push_hook(expected: &str) -> String {
    format!(
        "#!/bin/sh\n{MARKER}\nroot=$(git rev-parse --show-toplevel) || exit 2\n\
         {INTERPRETER_PROBE}\"$relkit_python\" - \"$root\" <<'PY' || exit 2\n\
         {HOOK_BODY_HEAD}{expected}{HOOK_BODY_TAIL}PY\n\
         exec \"$relkit_python\" \"$root/{PROJECTION_PATH}\" audit --push --owner --remote \"$1\"\n"
    )
}

/// The commit guard. It pins nothing: the copy it runs is the reviewed code, and the
/// owner policy it applies lives outside the repository.
pub fn commit_hook_content() -> String {
    format!(
        "#!/bin/sh\n{COMMIT_MARKER}\nroot=$(git rev-parse --show-toplevel) || exit 2\n\
         common=$(git rev-parse --path-format=absolute --git-common-dir) || exit 2\n\
         copy=\"$common/hooks/{COMMIT_COPY}\"\n\
         if [ ! -f \"$copy\" ]; then\n\
         \x20 echo \"release-kit commit guard: $copy is missing; run relkit protect install\" >&2\n\
         \x20 exit 2\n\
         fi\n\
         {INTERPRETER_PROBE}\
         exec \"$relkit_python\" \"$copy\" audit --commit --owner --root \"$root\" --message \"$1\" \
         >/dev/null\n"
    )
}

/// The pins of an intact current guard, read without evaluating any of its code: the
/// one `expected = ` line must be a dictionary of digests that, written back into the
/// template, gives the whole text.
fn recorded(text: &str) -> Option<Vec<(String, String)>> {
    let lines: Vec<&str> = pystr::splitlines(text)
        .into_iter()
        .filter_map(|line| line.strip_prefix("expected = "))
        .collect();
    let [line] = lines[..] else {
        return None;
    };
    let pins = parse_pins(line)?;
    let digest = |value: &str| {
        value.is_empty()
            || (value.len() == 64
                && value
                    .bytes()
                    .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')))
    };
    if !pins.iter().all(|(_, value)| digest(value)) {
        return None;
    }
    (pre_push_hook(&pins_repr(&pins)) == text).then_some(pins)
}

/// A dictionary of strings as Python's `repr` writes it, keys in order; anything else,
/// a repeated key included, is `None`. Only what `repr` writes needs reading: the text
/// must equal the template with the pins written back.
fn parse_pins(line: &str) -> Option<Vec<(String, String)>> {
    let mut rest = line.strip_prefix('{')?;
    let mut pins: Vec<(String, String)> = Vec::new();
    if let Some(after) = rest.strip_prefix('}') {
        return after.is_empty().then_some(pins);
    }
    loop {
        let (key, after) = parse_repr_str(rest)?;
        let (value, after) = parse_repr_str(after.strip_prefix(": ")?)?;
        if pins.iter().any(|(known, _)| *known == key) {
            return None;
        }
        pins.push((key, value));
        if let Some(after) = after.strip_prefix(", ") {
            rest = after;
        } else {
            return (after == "}").then_some(pins);
        }
    }
}

/// One string literal as `repr` writes it, and the text after it.
fn parse_repr_str(text: &str) -> Option<(String, &str)> {
    let quote = text
        .chars()
        .next()
        .filter(|quote| matches!(quote, '\'' | '"'))?;
    let mut value = String::new();
    let mut characters = text[1..].char_indices();
    while let Some((index, character)) = characters.next() {
        match character {
            _ if character == quote => return Some((value, &text[1 + index + 1..])),
            '\\' => {
                let (_, escaped) = characters.next()?;
                let width = match escaped {
                    '\\' | '\'' | '"' => {
                        value.push(escaped);
                        continue;
                    }
                    'n' | 'r' | 't' => {
                        value.push(match escaped {
                            'n' => '\n',
                            'r' => '\r',
                            _ => '\t',
                        });
                        continue;
                    }
                    'x' => 2,
                    'u' => 4,
                    'U' => 8,
                    _ => return None,
                };
                let digits: String = (0..width)
                    .map(|_| characters.next().map(|(_, digit)| digit))
                    .collect::<Option<_>>()?;
                let code = u32::from_str_radix(&digits, 16).ok()?;
                value.push(char::from_u32(code)?);
            }
            _ => value.push(character),
        }
    }
    None
}

/// Text as Python's text mode reads it: `\r\n` and a lone `\r` both end a line as `\n`.
fn universal_newlines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

/// Whether `bytes` are an intact zipapp pre-push guard, whatever inputs it pins.
fn zipapp_template(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| recorded(&universal_newlines(text)))
        .is_some()
}

/// What one Git lookup in `root` prints, or why it printed nothing usable.
fn git_output(root: &Path, arguments: &[&str], unavailable: &str) -> Result<String, String> {
    let output = git::run_bounded(
        git::command(root, arguments),
        None,
        GIT_TIMEOUT,
        &Cancel::new(),
        |error| match error {
            git::Unfinished::TimedOut => format!(
                "git {} timed out after {}s in {}",
                arguments.join(" "),
                GIT_TIMEOUT.as_secs(),
                root.display()
            ),
            git::Unfinished::CouldNotRun(error) => {
                format!("Git hook lookup could not run: {error}")
            }
        },
    )
    .map_err(|fault| fault.to_string())?;
    if !output.success() {
        return Err(output.message(unavailable));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Why a `core.hooksPath` hook does not hand over to the repository's own hook, or
/// `None` when it is a compatible dispatcher: executable, with `marker` as a line.
fn dispatcher_problem(path: &Path, name: &str, marker: &str) -> Option<String> {
    let text = match std::fs::read(path) {
        Ok(bytes) => universal_newlines(&String::from_utf8_lossy(&bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Some(format!(
                "compatible {name} dispatcher is not installed at {}; install an executable \
                 dispatcher containing `{marker}`",
                path.display()
            ));
        }
        Err(error) => {
            return Some(format!(
                "compatible {name} dispatcher cannot be read at {}: {error}",
                path.display()
            ));
        }
    };
    if !pystr::splitlines(&text).contains(&marker) {
        return Some(format!(
            "effective {name} hook is not a compatible repository dispatcher: {}; expected \
             `{marker}`",
            path.display()
        ));
    }
    if !executable(path) {
        return Some(format!(
            "compatible {name} dispatcher is not executable: {}",
            path.display()
        ));
    }
    None
}

/// Whether Git may execute `path`, as `os.access(path, os.X_OK)` answers: the caller's
/// execute permission on Unix; on Windows, which has no such bit, whether it exists.
fn executable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let Ok(name) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: `name` is a valid NUL-terminated string that outlives the call.
        unsafe { libc::access(name.as_ptr(), libc::X_OK) == 0 }
    }
    #[cfg(not(unix))]
    {
        std::fs::symlink_metadata(path).is_ok()
    }
}

/// Whether two resolved paths name the same file as Python's `Path` compares them:
/// without case and with either separator on Windows.
pub(crate) fn same_path(first: &Path, second: &Path) -> bool {
    if cfg!(windows) {
        let fold = |path: &Path| path.to_string_lossy().replace('/', "\\").to_lowercase();
        fold(first) == fold(second)
    } else {
        first == second
    }
}

#[cfg(test)]
mod tests;
