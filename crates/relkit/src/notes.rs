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

use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use crate::changelog;
use crate::config::{self, CONFIG_NAME, ChangelogProfile, Config};
use crate::output::Report;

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
}

/// Why the command stopped: the exit code, the error and where it is reported.
struct Failure {
    exit: u8,
    code: &'static str,
    message: String,
    /// What the line on standard error names before the message: a file, a file and a
    /// line, or `stdout`.
    shown: String,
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
            shown,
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
            shown: format!("{path}:{line}"),
            path: Some(path),
            line: Some(line),
        }
    }
}

/// Run `relkit notes` as `request` asks, record its result in `report` and return the
/// exit code: 0 with the entry written, 1 when the changelog has no valid entry for the
/// version, 2 when the policy, the changelog or the output cannot be used.
pub fn run(request: &Request, report: &mut Report) -> u8 {
    match notes(request, report) {
        Ok(()) => 0,
        Err(failure) => {
            let _ = writeln!(
                io::stderr(),
                "relkit notes: {}: {}",
                failure.shown,
                failure.message
            );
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
    let root = crate::owner::resolve(request.root);
    let source = join(&root, request.changelog);
    let policy_path = root.join(CONFIG_NAME);
    let policy = policy(&root).map_err(|message| Failure {
        exit: 2,
        code: "configuration_error",
        message,
        shown: policy_path.display().to_string(),
        path: None,
        line: None,
    })?;
    report.data.insert("hidden_changes".into(), Value::Null);
    report.data.insert("written".into(), Value::Null);

    let bytes = std::fs::read(&source)
        .map_err(|error| Failure::io(&source, format!("could not be read: {error}")))?;
    let text = config::decode_utf8(&bytes).map_err(|message| Failure::io(&source, message))?;
    let changelog = &policy.changelog;
    let profile = changelog.profile.unwrap_or(ChangelogProfile::Strict);
    let entry = changelog::entry_for(
        text,
        request.version,
        profile,
        changelog.first_version.as_deref(),
    )
    .map_err(|invalid| Failure::notes("invalid_notes", &source, invalid.line, invalid.message))?
    .ok_or_else(|| {
        let message = format!("no entry for {}", request.version);
        Failure::notes("missing_notes", &source, 1, message)
    })?;
    let notes = format!("{entry}\n");
    report.data.insert("version".into(), request.version.into());
    report.data.insert("notes".into(), notes.as_str().into());
    report.data.insert("output".into(), Value::Null);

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
            shown: "stdout".into(),
            path: None,
            line: None,
        })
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
