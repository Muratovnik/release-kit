//! Git commands relkit runs: in the audited repository, bounded in time, with replace
//! objects off, and their output kept as bytes.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use crate::fault::Fault;
use crate::process::{self, Cancel, Options, RunError};

/// How long one Git command may take.
pub const TIMEOUT: Duration = Duration::from_secs(120);

/// A Git command that ran to its end.
#[derive(Debug)]
pub struct Output {
    pub code: i64,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Output {
    pub fn success(&self) -> bool {
        self.code == 0
    }

    /// What Git said on standard error, or `fallback` when it said nothing.
    pub fn message(&self, fallback: &str) -> String {
        let said = String::from_utf8_lossy(&self.stderr).trim().to_owned();
        if said.is_empty() {
            fallback.to_owned()
        } else {
            said
        }
    }
}

/// `git` with `arguments`, in `root`, never reading replace objects.
pub fn command(root: &Path, arguments: &[&str]) -> Command {
    let mut command = Command::new("git");
    command
        .args(arguments)
        .current_dir(root)
        .env("GIT_NO_REPLACE_OBJECTS", "1");
    apart_from_the_machine(&mut command);
    command
}

/// In a unit test, `command` reads no global Git configuration: the repositories the
/// tests make see neither the hooks of the machine that runs them nor its other
/// settings, as on CI and as in the conformance cases. Elsewhere it leaves `command` as
/// it is.
pub fn apart_from_the_machine(command: &mut Command) {
    if cfg!(test) {
        // Git for Windows reads `/dev/null` as its null device too.
        command.env("GIT_CONFIG_GLOBAL", "/dev/null");
    }
}

/// Run Git in `root` with `arguments` and `stdin`, keeping its output.
pub fn run(
    root: &Path,
    arguments: &[&str],
    stdin: Option<Vec<u8>>,
    cancel: &Cancel,
) -> Result<Output, Fault> {
    let named = arguments
        .iter()
        .take(2)
        .copied()
        .collect::<Vec<_>>()
        .join(" ");
    run_bounded(
        command(root, arguments),
        stdin,
        TIMEOUT,
        cancel,
        |error| match error {
            Unfinished::TimedOut => format!(
                "git {named} timed out after {}s in {}",
                TIMEOUT.as_secs(),
                root.display()
            ),
            Unfinished::CouldNotRun(error) => format!("Git byte command could not run: {error}"),
        },
    )
}

/// Why a Git command produced no output, for the caller to word.
pub enum Unfinished<'a> {
    TimedOut,
    CouldNotRun(&'a std::io::Error),
}

/// Run a prepared Git `command`, wording a timeout or a failure to run with `describe`.
pub fn run_bounded(
    command: Command,
    stdin: Option<Vec<u8>>,
    timeout: Duration,
    cancel: &Cancel,
    describe: impl FnOnce(Unfinished) -> String,
) -> Result<Output, Fault> {
    let mut options = Options::capture(timeout, cancel);
    options.stdin = stdin;
    match process::run(command, options) {
        Ok(finished) => Ok(Output {
            code: finished.returncode(),
            stdout: finished.stdout,
            stderr: finished.stderr,
        }),
        Err(RunError::TimedOut) => Err(Fault::Failed(describe(Unfinished::TimedOut))),
        Err(RunError::Spawn(error) | RunError::Io(error)) => {
            Err(Fault::Failed(describe(Unfinished::CouldNotRun(&error))))
        }
        Err(RunError::Interrupted) => Err(Fault::Interrupted),
        Err(RunError::CleanupUnconfirmed(message)) => Err(Fault::CleanupUnconfirmed(message)),
    }
}

/// Objects read in one `git cat-file --batch` at most.
pub const BATCH_OBJECTS: usize = 128;
/// Bytes read in one batch at most; a single larger object is still read, alone.
pub const BATCH_BYTES: u64 = 64 * 1024 * 1024;

/// Split objects with their sizes into batches bounded by count and by bytes, so memory
/// stays bounded however large the objects are.
pub fn batches(sized: &[(String, u64)]) -> Vec<Vec<String>> {
    let mut all = Vec::new();
    let mut batch: Vec<String> = Vec::new();
    let mut total = 0;
    for (object_id, size) in sized {
        if !batch.is_empty() && (batch.len() >= BATCH_OBJECTS || total + size > BATCH_BYTES) {
            all.push(std::mem::take(&mut batch));
            total = 0;
        }
        batch.push(object_id.clone());
        total += size;
    }
    if !batch.is_empty() {
        all.push(batch);
    }
    all
}

/// The content of each object in `object_ids`, in order, each checked to be of
/// `expected_type`.
pub fn batch_objects(
    root: &Path,
    object_ids: &[String],
    expected_type: &str,
    cancel: &Cancel,
) -> Result<Vec<(String, Vec<u8>)>, Fault> {
    if object_ids.is_empty() {
        return Ok(Vec::new());
    }
    let mut input = object_ids.join("\n").into_bytes();
    input.push(b'\n');
    let output = run_bounded(
        command(root, &["cat-file", "--batch"]),
        Some(input),
        TIMEOUT,
        cancel,
        |error| match error {
            Unfinished::TimedOut => "Git blob reader timed out".into(),
            Unfinished::CouldNotRun(error) => format!("Git blob reader could not run: {error}"),
        },
    )?;
    if !output.success() {
        return Err(Fault::Failed(output.message("git cat-file --batch failed")));
    }
    let stdout = &output.stdout;
    let mut answer = Vec::with_capacity(object_ids.len());
    let mut offset = 0;
    for _ in object_ids {
        let line_end = stdout[offset..]
            .iter()
            .position(|byte| *byte == b'\n')
            .map(|position| offset + position)
            .ok_or_else(|| Fault::failed("git cat-file returned a truncated header"))?;
        let header = String::from_utf8_lossy(&stdout[offset..line_end]).into_owned();
        let fields: Vec<&str> = header.rsplitn(3, ' ').collect();
        let size = match fields.as_slice() {
            [size, kind, _] if *kind == expected_type => size.parse::<usize>().ok(),
            _ => None,
        }
        .ok_or_else(|| {
            Fault::Failed(format!(
                "git cat-file returned an unexpected header: {header}"
            ))
        })?;
        let start = line_end + 1;
        let end = start + size;
        if end >= stdout.len() {
            return Err(Fault::failed("git cat-file returned a truncated blob"));
        }
        answer.push((fields[2].to_owned(), stdout[start..end].to_vec()));
        offset = end + 1;
    }
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sized(sizes: &[u64]) -> Vec<(String, u64)> {
        sizes
            .iter()
            .enumerate()
            .map(|(index, size)| (format!("o{index}"), *size))
            .collect()
    }

    #[test]
    fn batches_are_bounded_by_bytes_and_a_large_object_goes_alone() {
        let half = BATCH_BYTES / 2;
        let split = batches(&sized(&[half, half, 1, BATCH_BYTES * 2, 1]));
        assert_eq!(
            split,
            vec![vec!["o0", "o1"], vec!["o2"], vec!["o3"], vec!["o4"]]
        );
    }

    #[test]
    fn batches_are_bounded_by_count() {
        let split = batches(&sized(&[1; BATCH_OBJECTS + 1]));
        assert_eq!(
            split.iter().map(Vec::len).collect::<Vec<_>>(),
            [BATCH_OBJECTS, 1]
        );
        assert!(batches(&[]).is_empty());
    }

    #[test]
    fn objects_are_read_in_order_with_their_bytes() {
        let directory = tempfile::tempdir().expect("directory");
        let root = directory.path();
        let cancel = Cancel::new();
        let git = |arguments: &[&str], input: Option<Vec<u8>>| {
            let output = run(root, arguments, input, &cancel).expect("git");
            assert!(output.success(), "{}", output.message("git failed"));
            String::from_utf8(output.stdout)
                .expect("UTF-8")
                .trim()
                .to_owned()
        };
        git(&["init", "-q"], None);
        let first = git(&["hash-object", "-w", "--stdin"], Some(b"one\r\n".to_vec()));
        let second = git(&["hash-object", "-w", "--stdin"], Some(b"\x00two".to_vec()));
        let read = batch_objects(root, &[second.clone(), first.clone()], "blob", &cancel)
            .expect("objects");
        assert_eq!(
            read,
            vec![
                (second, b"\x00two".to_vec()),
                (first.clone(), b"one\r\n".to_vec())
            ]
        );
        let error = batch_objects(root, &[first], "tree", &cancel).expect_err("not a tree");
        assert!(
            error
                .to_string()
                .starts_with("git cat-file returned an unexpected header: "),
            "{error}"
        );
    }

    #[test]
    fn a_failing_command_keeps_its_code_and_message() {
        let directory = tempfile::tempdir().expect("directory");
        let cancel = Cancel::new();
        // A repository named outright, so that no repository above the temporary
        // directory can answer.
        let arguments = ["--git-dir=missing-repository", "rev-parse", "--git-dir"];
        let output = run(directory.path(), &arguments, None, &cancel).expect("ran");
        assert!(!output.success());
        assert!(output.message("fallback").contains("not a git repository"));
        let quiet = Output {
            code: 1,
            stdout: Vec::new(),
            stderr: b" \n".to_vec(),
        };
        assert_eq!(quiet.message("fallback"), "fallback");
    }
}
