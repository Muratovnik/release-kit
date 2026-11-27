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
//! A tree on the pin layout (`.github/relkit.pin`) is judged by the native guard,
//! [`native`], instead.

mod distribution;
pub mod native;

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::config::{CONFIG_NAME, Config};
use crate::git;
use crate::output::Report;
use crate::owner;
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
    match native::applies(root) {
        Ok(true) => {
            let (failure, commit_warning) = native::check(root, config);
            return Checked {
                sandbox: false,
                failure,
                commit_warning,
            };
        }
        Ok(false) => {}
        Err(failure) => {
            return Checked {
                sandbox: false,
                failure: Some(failure),
                commit_warning: None,
            };
        }
    }
    Checked {
        sandbox: false,
        failure: problem(root, config),
        commit_warning: commit_guard_problem(root),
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
    match native::applies(root) {
        Ok(true) => return native::problem(root, config),
        Ok(false) => {}
        Err(failure) => return Some(failure),
    }
    let path = match hook_path(root, "pre-push") {
        Ok(path) => path,
        Err(error) => return Some(format!("owner pre-push guard cannot be verified: {error}")),
    };
    let Ok(bytes) = std::fs::read(&path) else {
        return Some(format!(
            "owner pre-push guard is not installed at {}; run `relkit protect install`",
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
    let text = String::from_utf8(bytes)
        .ok()
        .map(|text| universal_newlines(&text));
    if text.as_deref() != Some(hook_content(&current).as_str()) {
        let Some(recorded) = text.as_deref().and_then(recorded) else {
            return Some(format!(
                "owner pre-push guard has drifted: {path}; pre-push hook {path} is not an \
                 intact supported release-kit guard template; review it, then run `relkit \
                 protect install`; manual owner review is required",
                path = path.display()
            ));
        };
        let changes = digest_changes(&recorded, &current);
        if !changes.is_empty() {
            return Some(format!(
                "owner pre-push guard has drifted: {}\n  {}\nReview these exact inputs and \
                 obtain any project-required hook permission; then run `relkit update \
                 --refresh-guard` (or `relkit protect install`).",
                path.display(),
                changes.join("\n  ")
            ));
        }
        // The same pins in another order: the guard still enforces them.
    }
    if !executable(&path) {
        return Some(format!(
            "owner pre-push guard is not executable: {}; run `relkit protect install`",
            path.display()
        ));
    }
    let effective = match effective_hook_path(root, "pre-push") {
        Ok(effective) => effective,
        Err(error) => {
            return Some(format!(
                "effective pre-push dispatcher cannot be verified: {error}"
            ));
        }
    };
    if same_path(&effective, &path) {
        return None;
    }
    dispatcher_problem(&effective, "pre-push", COMPATIBLE_DISPATCHER_MARKER)
}

/// Why commits are not being checked against the owner policy, or `None`. An adopter's
/// own commit-msg hook that runs `audit --commit` is accepted: chaining the check into
/// an existing hook is the documented alternative to the managed guard.
pub fn commit_guard_problem(root: &Path) -> Option<String> {
    let located = hook_path(root, "commit-msg")
        .and_then(|path| Ok((effective_hook_path(root, "commit-msg")?, path)));
    let (effective, path) = match located {
        Ok(located) => located,
        Err(error) => return Some(format!("owner commit guard cannot be verified: {error}")),
    };
    let text = match std::fs::read(&path) {
        Ok(bytes) => universal_newlines(&String::from_utf8_lossy(&bytes)),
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
    if text.contains(COMMIT_MARKER) {
        if text != commit_hook_content() {
            return Some(format!(
                "owner commit guard has drifted: {}; run `relkit protect install`",
                path.display()
            ));
        }
        let copy = path.with_file_name(COMMIT_COPY);
        let Ok(payload) = std::fs::read(&copy) else {
            return Some(format!(
                "owner commit guard runs {}, which is missing; run `relkit protect install`",
                copy.display()
            ));
        };
        if let Some(version) = distribution::version(&payload)
            && distribution::older(&version, COMMIT_AUDIT_VERSION)
        {
            return Some(format!(
                "owner commit guard runs release-kit {version}, which has no `audit --commit`; \
                 run `relkit protect install`"
            ));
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
    if same_path(&effective, &path) {
        return None;
    }
    dispatcher_problem(&effective, "commit-msg", COMMIT_DISPATCHER_MARKER).map(|problem| {
        format!(
            "{problem}; Git may never run the commit guard at {}",
            path.display()
        )
    })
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

/// The repository's own hook `name`, in the common Git directory, where every worktree
/// and a `core.hooksPath` dispatcher find it.
fn hook_path(root: &Path, name: &str) -> Result<PathBuf, String> {
    let common = git_path(
        root,
        &["rev-parse", "--git-common-dir"],
        "Git hook path is unavailable",
    )?;
    Ok(owner::resolve(&root.join(common).join("hooks").join(name)))
}

/// The hook `name` Git actually runs, which `core.hooksPath` moves.
fn effective_hook_path(root: &Path, name: &str) -> Result<PathBuf, String> {
    let hook = format!("hooks/{name}");
    let path = git_path(
        root,
        &["rev-parse", "--git-path", &hook],
        "effective Git hook path is unavailable",
    )?;
    Ok(owner::resolve(&root.join(path)))
}

/// The path one `git rev-parse` prints in `root`, or why there is none.
fn git_path(root: &Path, arguments: &[&str], unavailable: &str) -> Result<PathBuf, String> {
    let printed = git_output(root, arguments, unavailable)?;
    Ok(PathBuf::from(pystr::strip(&printed)))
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
