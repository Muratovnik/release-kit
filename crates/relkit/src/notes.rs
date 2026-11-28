//! `relkit notes VERSION`: the changelog entry for a version, for use as release notes.
//!
//! The entry is read from the committed changelog, held to the `[changelog] profile`,
//! and written out as the changelog spells it, its line endings included, with one
//! newline after it: to standard output, or to the `--output` file, which is replaced
//! only once the new text is written beside it. Standard output carries nothing else, so
//! it can be redirected into a file; on a failure it stays empty.
//!
//! Without a declared profile the entry is read by the `strict` rules, the rules a
//! release already reads such a changelog by, so `--strict` changes nothing here.
//!
//! With `--draft` the entry comes from git-cliff instead (`draft`) and is held to the
//! same profile; `--write` then composes it into the changelog (`write`) for a person to
//! review and commit.

use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use crate::changelog;
use crate::config::{self, CONFIG_NAME, ChangelogProfile, Config};
use crate::fault::Fault;
use crate::output::Report;

pub mod draft;
pub mod write;

/// What one `relkit notes` invocation asks for.
pub struct Request<'a> {
    /// The repository: its relkit.toml, and the base of a relative changelog and output.
    pub root: &'a Path,
    pub version: &'a str,
    pub changelog: &'a Path,
    /// The file to write the entry to instead of standard output.
    pub output: Option<&'a Path>,
    /// The entry goes into the JSON envelope rather than to standard output.
    pub json: bool,
    /// Draft the entry with git-cliff instead of reading the changelog.
    pub draft: bool,
    /// Compose the drafted entry into the changelog.
    pub write: bool,
    /// The exact previous tag a draft's range starts at; empty for none.
    pub from_tag: &'a str,
}

/// Why the command stopped: the exit code, the error and where it is reported.
struct Failure {
    exit: u8,
    code: &'static str,
    message: String,
    /// What the line on standard error names before the message: a file, a file and a
    /// line, or `stdout`; nothing for an error of the invocation or of a draft.
    shown: Option<String>,
    path: Option<String>,
    line: Option<usize>,
}

impl Failure {
    /// A file relkit could not read or write: exit 2, `io_error` naming it.
    fn io(path: &Path, message: impl Into<String>) -> Failure {
        let shown = path.display().to_string();
        Failure {
            exit: 2,
            code: "io_error",
            message: message.into(),
            path: Some(shown.clone()),
            shown: Some(shown),
            line: None,
        }
    }

    /// The changelog has no usable entry: exit 1, the error at its line.
    fn notes(code: &'static str, path: &Path, line: usize, message: String) -> Failure {
        let path = path.display().to_string();
        Failure {
            exit: 1,
            code,
            message,
            shown: Some(format!("{path}:{line}")),
            path: Some(path),
            line: Some(line),
        }
    }

    /// A draft that could not be produced, or flags that ask for none: exit 2,
    /// `generation_error`.
    fn generation(message: impl Into<String>) -> Failure {
        Failure {
            exit: 2,
            code: "generation_error",
            message: message.into(),
            shown: None,
            path: None,
            line: None,
        }
    }

    /// The step of a draft that did not complete, by its class.
    fn draft(fault: Fault, json: bool) -> Failure {
        let (exit, code) = match &fault {
            Fault::Interrupted => (if json { 3 } else { 130 }, "interrupted"),
            Fault::CleanupUnconfirmed(_) => (2, "generation_cleanup_unconfirmed"),
            Fault::Failed(_) | Fault::NotImplemented(_) => (2, "generation_error"),
        };
        Failure {
            exit,
            code,
            ..Failure::generation(fault.to_string())
        }
    }

    /// `--write` refused for the changelog at `path`: exit 2, `write_refused`.
    fn write_refused(path: &Path, line: Option<usize>, message: String) -> Failure {
        let path = path.display().to_string();
        Failure {
            exit: 2,
            code: "write_refused",
            message,
            shown: Some(match line {
                Some(line) => format!("{path}:{line}"),
                None => path.clone(),
            }),
            path: Some(path),
            line,
        }
    }
}

/// Run `relkit notes` as `request` asks, record its result in `report` and return the
/// exit code: 0 with the entry written, 1 when the changelog has no valid entry for the
/// version, 2 when the policy, the changelog, the draft or the output cannot be used.
pub fn run(request: &Request, report: &mut Report) -> u8 {
    match notes(request, report) {
        Ok(()) => 0,
        Err(failure) => {
            let _ = match &failure.shown {
                Some(shown) => writeln!(io::stderr(), "relkit notes: {shown}: {}", failure.message),
                None => writeln!(io::stderr(), "relkit notes: {}", failure.message),
            };
            let location = failure
                .path
                .map(|path| ("path", Value::from(path)))
                .into_iter()
                .chain(failure.line.map(|line| ("line", Value::from(line))));
            report.error_at(failure.code, failure.message, location);
            failure.exit
        }
    }
}

fn notes(request: &Request, report: &mut Report) -> Result<(), Failure> {
    let version = request.version;
    if !request.from_tag.is_empty() && !request.draft {
        return Err(Failure::generation(format!(
            "--from-tag is only valid with --draft; use `relkit notes {version} --draft \
             --from-tag {}`",
            request.from_tag
        )));
    }
    if request.write && !request.draft {
        return Err(Failure::generation(format!(
            "--write is only valid with --draft; it composes a drafted entry into the \
             changelog: use `relkit notes {version} --draft --write`"
        )));
    }
    let root = crate::owner::resolve(request.root);
    let source = join(&root, request.changelog);
    let policy_path = root.join(CONFIG_NAME);
    let policy = policy(&root).map_err(|message| Failure {
        exit: 2,
        code: "configuration_error",
        message,
        shown: Some(policy_path.display().to_string()),
        path: None,
        line: None,
    })?;
    report.data.insert("hidden_changes".into(), Value::Null);
    report.data.insert("written".into(), Value::Null);
    let changelog = &policy.changelog;

    // A draft is held to the profile the published entry must satisfy, so a template
    // that emits the wrong layout fails here rather than at release.
    let (text, read_from) = if request.draft {
        let drafted = draft::draft(&draft::Request {
            root: &root,
            version,
            from_tag: request.from_tag,
            changelog,
            repository: policy
                .release
                .as_ref()
                .map_or("", |release| release.repository.as_str()),
            cancel: crate::process::interrupts(),
        })
        .map_err(|fault| Failure::draft(fault, request.json))?;
        if let Some(hidden) = &drafted.hidden {
            // A review hint, not a verdict: the draft is still held to the profile below.
            let changes = hidden.iter().map(draft::HiddenChange::to_json).collect();
            report
                .data
                .insert("hidden_changes".into(), Value::Array(changes));
            let mut stderr = io::stderr().lock();
            for line in draft::review_lines(hidden) {
                let _ = writeln!(stderr, "relkit notes: {line}");
            }
        }
        (drafted.text, root.join("<generated>"))
    } else {
        let bytes = std::fs::read(&source)
            .map_err(|error| Failure::io(&source, format!("could not be read: {error}")))?;
        let text = config::decode_utf8(&bytes).map_err(|message| Failure::io(&source, message))?;
        (text.to_owned(), source.clone())
    };
    let profile = changelog.profile.unwrap_or(ChangelogProfile::Strict);
    let first_version = changelog.first_version.as_deref();
    let entry = changelog::entry_for(&text, version, profile, first_version)
        .map_err(|invalid| {
            Failure::notes("invalid_notes", &read_from, invalid.line, invalid.message)
        })?
        .ok_or_else(|| {
            let message = format!("no entry for {version}");
            Failure::notes("missing_notes", &read_from, 1, message)
        })?;
    let notes = format!("{entry}\n");
    report.data.insert("version".into(), version.into());
    report.data.insert("notes".into(), notes.as_str().into());
    report.data.insert("output".into(), Value::Null);

    if request.write {
        write_entry(&source, entry, version, profile, first_version)?;
        report
            .data
            .insert("written".into(), source.display().to_string().into());
        let highlights = if profile == ChangelogProfile::ConventionalChangelog {
            ", add a Highlights paragraph if readers need context,"
        } else {
            ""
        };
        let _ = writeln!(
            io::stderr(),
            "relkit notes: wrote the {version} entry into {}; review it{highlights} and \
             commit it",
            source.display()
        );
    }

    if let Some(output) = request.output {
        let output = join(&root, output);
        if replaces(&output, [&source, &policy_path]) {
            return Err(Failure::io(
                &output,
                "output must not replace the changelog or its policy",
            ));
        }
        replace_text(&output, &notes).map_err(|error| Failure::io(&output, error.to_string()))?;
        report
            .data
            .insert("output".into(), output.display().to_string().into());
        return Ok(());
    }
    if request.json {
        return Ok(());
    }
    let mut stdout = io::stdout().lock();
    stdout
        .write_all(notes.as_bytes())
        .and_then(|()| stdout.flush())
        .map_err(|error| Failure {
            exit: 2,
            code: "io_error",
            message: error.to_string(),
            shown: Some("stdout".into()),
            path: None,
            line: None,
        })
}

/// Compose the validated `entry` into the changelog at `path`, refusing a changelog that
/// already has an entry for `version`, does not exist, or with the entry would not yield
/// it back under `profile`. The file is replaced only once the new text is written.
fn write_entry(
    path: &Path,
    entry: &str,
    version: &str,
    profile: ChangelogProfile,
    first_version: Option<&str>,
) -> Result<(), Failure> {
    let refuse = |line: Option<usize>, message: String| Failure::write_refused(path, line, message);
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(refuse(
                None,
                "--write needs an existing changelog; create it with its title first".into(),
            ));
        }
        Err(error) => return Err(Failure::io(path, format!("could not be read: {error}"))),
    };
    let current = config::decode_utf8(&bytes).map_err(|message| Failure::io(path, message))?;
    if changelog::has_entry(current, version) {
        return Err(refuse(
            None,
            format!("already has an entry for {version}; edit that entry instead"),
        ));
    }
    let composed = write::compose(current, entry);
    match changelog::entry_for(&composed, version, profile, first_version) {
        Err(invalid) => {
            return Err(refuse(
                Some(invalid.line),
                format!(
                    "the changelog with this entry would not pass the {} profile: {}",
                    profile_name(profile),
                    invalid.message
                ),
            ));
        }
        Ok(None) => {
            return Err(refuse(
                None,
                format!("the changelog with this entry would still have no entry for {version}"),
            ));
        }
        Ok(Some(_)) => {}
    }
    replace_text(path, &composed).map_err(|error| Failure::io(path, error.to_string()))
}

/// The profile's name as `relkit.toml` spells it.
fn profile_name(profile: ChangelogProfile) -> &'static str {
    match profile {
        ChangelogProfile::Strict => "strict",
        ChangelogProfile::ConventionalChangelog => "conventional-changelog",
    }
}

/// The repository's relkit.toml; a repository without one has the defaults.
fn policy(root: &Path) -> Result<Config, String> {
    let text = match std::fs::read(root.join(CONFIG_NAME)) {
        Ok(bytes) => config::read_utf8(&bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(error.to_string()),
    }
    .map_err(|error| format!("{CONFIG_NAME} could not be read: {error}"))?;
    config::parse(root, &text).map_err(|error| error.to_string())
}

/// `path` relative to `root`, as Python's `root / path` spells it: an absolute `path`
/// stands for itself, and `.` components and doubled separators are dropped.
fn join(root: &Path, path: &Path) -> PathBuf {
    let mut joined = root.to_path_buf();
    for component in path.components() {
        if component != Component::CurDir {
            joined.push(component);
        }
    }
    joined
}

/// Whether writing `output` would replace one of `sources`: the same path once links are
/// resolved, or the same file through a hard link.
fn replaces(output: &Path, sources: [&Path; 2]) -> bool {
    let output = crate::owner::resolve(output);
    sources.into_iter().any(|source| {
        let source = crate::owner::resolve(source);
        crate::guard::same_path(&output, &source) || crate::storage::same_file(&output, &source)
    })
}

/// Write `text` beside `path`, then put it in `path`'s place, so a failure leaves the
/// previous file as it was and no temporary file behind.
fn replace_text(path: &Path, text: &str) -> io::Result<()> {
    let parent = path.parent().unwrap_or(Path::new(""));
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_default();
    let (temporary, mut file) =
        crate::storage::make_unique_file(parent, &format!(".{name}."), ".tmp")?;
    let written = file.write_all(text.as_bytes()).and_then(|()| file.flush());
    drop(file);
    let replaced = written.and_then(|()| std::fs::rename(&temporary, path));
    if replaced.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    replaced
}

#[cfg(test)]
mod tests;
