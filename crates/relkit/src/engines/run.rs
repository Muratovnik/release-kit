//! The engines' runs over the snapshot. Betterleaks and Lychee own their findings and
//! exit codes; relkit gives each a verified executable, the snapshot, a temporary
//! directory of its own inside the run's workspace and one stable command.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::fault::Fault;
use crate::inventory::{GitPath, Scope};
use crate::process::{self, Cancel, Options, RunError, Sink};
use crate::storage::{self, Workspace};

/// The exit code relkit asks Betterleaks to report findings with.
pub const BETTERLEAKS_FINDINGS_EXIT: i64 = 10;
/// Lychee's exit code for broken links.
pub const LYCHEE_FINDINGS_EXIT: i64 = 2;
/// What a project without its own policy file is scanned with: the engine's maintained
/// rules and nothing else, whatever configuration the environment or the home
/// directory would otherwise lead the engine to.
pub const BETTERLEAKS_DEFAULT_POLICY: &str = "[extend]\nuseDefault = true\n";
/// How long one engine may run, all of its invocations together.
pub const TIMEOUT: Duration = Duration::from_secs(600);
/// Bytes of literal path arguments in one Lychee invocation.
const LYCHEE_ARGUMENT_BYTES: usize = 16 * 1024;

/// What every engine run of one audit shares.
pub struct Context<'a> {
    pub root: &'a Path,
    pub workspace: &'a mut Workspace,
    pub snapshot: &'a Path,
    /// Where the engines' standard output goes: relkit's, or its standard error when
    /// standard output carries the JSON result.
    pub stdout: Sink,
    pub cancel: &'a Cancel,
}

/// Scan with Betterleaks under the project's policy `config`, or the engine's default
/// rules when the project has none. Returns the engine's exit code.
///
/// The worktree scope scans the snapshot as a directory, under the worktree's policy.
/// The index scope scans what the next commit adds, in the engine's pre-commit mode
/// over the staged change, under the policy the index holds: the engine runs in the
/// index's snapshot, so the files that policy names relatively are the index's too.
pub fn betterleaks(
    executable: &Path,
    config: &str,
    scope: Scope,
    context: &mut Context,
) -> Result<i64, Fault> {
    let mut command = betterleaks_command(executable, config, scope, context)?;
    match scope {
        Scope::Worktree => {
            command
                .arg("dir")
                .arg(context.snapshot)
                .current_dir(context.root);
        }
        Scope::Index => {
            command
                .arg("git")
                .arg(canonical(context.root))
                .args(["--pre-commit", "--staged"])
                .current_dir(context.snapshot);
        }
    }
    let deadline = Instant::now() + TIMEOUT;
    run_owned(
        context,
        command,
        ("Betterleaks", BETTERLEAKS_FINDINGS_EXIT),
        "runtime-betterleaks",
        deadline,
    )
}

/// Scan the commits `log_opts` selects, as `git log` options, with Betterleaks in its
/// Git mode, under the worktree's policy `config` or the engine's default rules.
/// Returns the engine's exit code. The snapshot is not read.
pub fn betterleaks_git(
    executable: &Path,
    config: &str,
    log_opts: &str,
    context: &mut Context,
) -> Result<i64, Fault> {
    let mut command = betterleaks_command(executable, config, Scope::Worktree, context)?;
    command
        .arg("git")
        .arg(context.root)
        .arg(format!("--log-opts={log_opts}"))
        .current_dir(context.root);
    let deadline = Instant::now() + TIMEOUT;
    run_owned(
        context,
        command,
        ("Betterleaks", BETTERLEAKS_FINDINGS_EXIT),
        "runtime-betterleaks",
        deadline,
    )
}

/// Betterleaks with relkit's options, its environment and the policy of `scope` it
/// scans under, before its mode.
fn betterleaks_command(
    executable: &Path,
    config: &str,
    scope: Scope,
    context: &mut Context,
) -> Result<Command, Fault> {
    let environment = git_environment(context.root)?;
    let policy_root = match scope {
        Scope::Worktree => context.root,
        Scope::Index => context.snapshot,
    };
    let mut project_policy = config
        .split('/')
        .fold(policy_root.to_path_buf(), |path, part| path.join(part));
    if scope == Scope::Index {
        project_policy = storage::inside(context.snapshot, &project_policy)?;
    }
    let policy = if std::fs::symlink_metadata(&project_policy).is_ok() {
        project_policy
    } else {
        let default = context.workspace.child("default-policy.toml")?;
        std::fs::write(&default, BETTERLEAKS_DEFAULT_POLICY)
            .map_err(|error| Fault::Failed(format!("{}: {error}", default.display())))?;
        context.workspace.remember_written(&default)?;
        default
    };
    let mut command = Command::new(executable);
    command
        .args([
            "--no-banner",
            "--no-color",
            "--redact",
            "--verbose",
            "--exit-code",
        ])
        .arg(BETTERLEAKS_FINDINGS_EXIT.to_string())
        .arg("--config")
        .arg(&policy)
        .envs(environment);
    Ok(command)
}

/// What Betterleaks's environment adds to relkit's: replace objects off, and the audited
/// root, and only it, made a safe directory for the Git it runs, after any configuration
/// the environment already passes Git.
fn git_environment(root: &Path) -> Result<Vec<(String, OsString)>, Fault> {
    let count = std::env::var("GIT_CONFIG_COUNT").unwrap_or_else(|_| "0".into());
    let count: i64 = count
        .trim()
        .parse()
        .map_err(|_| Fault::failed("GIT_CONFIG_COUNT is not a valid integer"))?;
    if count < 0 {
        return Err(Fault::failed("GIT_CONFIG_COUNT must not be negative"));
    }
    let safe = canonical(root);
    Ok(vec![
        ("GIT_NO_REPLACE_OBJECTS".to_owned(), OsString::from("1")),
        (
            "GIT_CONFIG_COUNT".to_owned(),
            (count + 1).to_string().into(),
        ),
        (format!("GIT_CONFIG_KEY_{count}"), "safe.directory".into()),
        (format!("GIT_CONFIG_VALUE_{count}"), safe.into_os_string()),
    ])
}

/// The audited root resolved, as the Git the engine runs names it; as given when it
/// cannot be resolved.
fn canonical(root: &Path) -> PathBuf {
    dunce::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
}

/// Check the Markdown files of the snapshot for broken local links with Lychee,
/// offline. Returns 0 without running Lychee when there are none.
pub fn lychee(
    executable: &Path,
    markdown: &[&GitPath],
    context: &mut Context,
) -> Result<i64, Fault> {
    if markdown.is_empty() {
        return Ok(0);
    }
    let (file_inputs, argument_batches) = lychee_inputs(markdown);
    let inputs = context.workspace.child("markdown-inputs.txt")?;
    let mut listed = file_inputs.join(&b'\n');
    listed.push(b'\n');
    write_new(&inputs, &listed)?;
    context.workspace.remember_written(&inputs)?;
    let deadline = Instant::now() + TIMEOUT;
    let mut verdict = 0;
    for (index, arguments) in argument_batches.iter().enumerate() {
        let mut command = Command::new(executable);
        command
            .args(["--offline", "--no-progress", "--mode", "plain"])
            .current_dir(context.snapshot);
        if index == 0 && !file_inputs.is_empty() {
            command.arg("--files-from").arg(&inputs);
        }
        if !arguments.is_empty() {
            command.arg("--");
            command.args(arguments.iter().map(|argument| os_string(argument)));
        }
        let runtime = if index == 0 {
            "runtime-lychee".to_owned()
        } else {
            format!("runtime-lychee-{index}")
        };
        let code = run_owned(
            context,
            command,
            ("Lychee", LYCHEE_FINDINGS_EXIT),
            &runtime,
            deadline,
        )?;
        if code != 0 && code != LYCHEE_FINDINGS_EXIT {
            return Ok(code);
        }
        if code == LYCHEE_FINDINGS_EXIT {
            verdict = code;
        }
    }
    Ok(verdict)
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), Fault> {
    use std::io::Write;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(|error| Fault::Failed(format!("{}: {error}", path.display())))
}

fn os_string(bytes: &[u8]) -> OsString {
    #[cfg(unix)]
    {
        std::os::unix::ffi::OsStringExt::from_vec(bytes.to_vec())
    }
    #[cfg(not(unix))]
    {
        String::from_utf8_lossy(bytes).into_owned().into()
    }
}

/// Paths as Lychee inputs that keep them literal through its line and glob grammar:
/// each is prefixed with `./`, which also keeps it from reading as a comment, a URL or
/// an option, and each glob character is wrapped in a class of itself. Paths go in one
/// input file, one per line; only a path with a line break goes on the command line, in
/// batches bounded in bytes.
pub fn lychee_inputs(paths: &[&GitPath]) -> (Vec<Vec<u8>>, Vec<Vec<Vec<u8>>>) {
    let mut file_inputs = Vec::new();
    let mut argument_batches: Vec<Vec<Vec<u8>>> = vec![Vec::new()];
    let mut used = 0;
    for path in paths {
        let mut literal = b"./".to_vec();
        for byte in path.as_bytes() {
            if b"*?[]".contains(byte) {
                literal.extend_from_slice(&[b'[', *byte, b']']);
            } else {
                literal.push(*byte);
            }
        }
        if !path
            .as_bytes()
            .iter()
            .any(|byte| *byte == b'\n' || *byte == b'\r')
        {
            file_inputs.push(literal);
            continue;
        }
        // Room for each argument's pointer and quoting within the batch.
        let size = literal.len() + 64;
        let last = argument_batches.last_mut().expect("one batch at least");
        if !last.is_empty() && used + size > LYCHEE_ARGUMENT_BYTES {
            argument_batches.push(Vec::new());
            used = 0;
        }
        argument_batches
            .last_mut()
            .expect("one batch at least")
            .push(literal);
        used += size;
    }
    (file_inputs, argument_batches)
}

/// Whether Betterleaks can keep its compiled regular expression engine below `local`, the
/// user's `%LOCALAPPDATA%`. It panics when that cache exists and refuses a write, as in a
/// sandbox that lets a process write only to its project; elsewhere the shared cache
/// saves it a quarter of a second in every run, so it is left alone.
#[cfg(windows)]
fn regex_cache_takes_writes(local: &Path) -> bool {
    let cache = local.join("com.github.wasilibs");
    if !cache.is_dir() {
        return takes_writes(local);
    }
    let Ok(entries) = std::fs::read_dir(&cache) else {
        return false;
    };
    // One directory for each version of the engine's runtime.
    let versions = entries.flatten().map(|entry| entry.path());
    takes_writes(&cache)
        && versions
            .filter(|path| path.is_dir())
            .all(|path| takes_writes(&path))
}

/// Whether a file can be written in `directory`, renamed there and removed, which is what
/// the cache does with each entry.
#[cfg(windows)]
fn takes_writes(directory: &Path) -> bool {
    let name = format!(".relkit-probe-{}", std::process::id());
    let (written, renamed) = (directory.join(format!("{name}.tmp")), directory.join(&name));
    let moved = std::fs::write(&written, b"probe")
        .and_then(|()| std::fs::rename(&written, &renamed))
        .is_ok();
    let left = if moved { renamed } else { written };
    std::fs::remove_file(left).is_ok() && moved
}

/// Run an engine, given by its name and its exit code for findings, with a temporary directory of its own named `runtime_name`, which a
/// successful run discards and an operational failure keeps as the diagnostic.
fn run_owned(
    context: &mut Context,
    mut command: Command,
    (engine, findings_exit): (&str, i64),
    runtime_name: &str,
    deadline: Instant,
) -> Result<i64, Fault> {
    let runtime = context.workspace.child(runtime_name)?;
    std::fs::create_dir(&runtime)
        .map_err(|error| Fault::Failed(format!("{}: {error}", runtime.display())))?;
    context.workspace.remember_directory(&runtime)?;
    context.workspace.scratch(&runtime)?;
    command.envs(storage::confinement(&runtime)?);
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA")
        && !regex_cache_takes_writes(Path::new(&local))
    {
        command.env("LOCALAPPDATA", &runtime);
    }
    let timeout = deadline.saturating_duration_since(Instant::now());
    let timed_out = || {
        Fault::Failed(format!(
            "publication engine timed out: {engine} did not finish within {}s",
            TIMEOUT.as_secs()
        ))
    };
    if timeout.is_zero() {
        return Err(timed_out());
    }
    let options = Options {
        timeout,
        stdin: None,
        stdout: context.stdout,
        stderr: Sink::Stderr,
        cancel: context.cancel,
    };
    let program = command.get_program().to_owned();
    let code = match process::run(command, options) {
        Ok(finished) => finished.returncode(),
        Err(RunError::TimedOut) => return Err(timed_out()),
        Err(RunError::Spawn(error) | RunError::Io(error)) => {
            return Err(Fault::Failed(format!(
                "could not run {}: {error}",
                Path::new(&program).display()
            )));
        }
        Err(RunError::Interrupted) => return Err(Fault::Interrupted),
        Err(RunError::CleanupUnconfirmed(message)) => {
            return Err(Fault::CleanupUnconfirmed(message));
        }
    };
    if code != 0 && code != findings_exit {
        context.workspace.retain_scratch();
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(names: &[&[u8]]) -> Vec<GitPath> {
        names.iter().map(|name| GitPath::new(*name)).collect()
    }

    #[test]
    fn lychee_inputs_keep_paths_literal() {
        let owned = paths(&[b"README.md", b"docs/a*b?[c].md", b"line\nbreak.md"]);
        let borrowed: Vec<&GitPath> = owned.iter().collect();
        let (files, batches) = lychee_inputs(&borrowed);
        assert_eq!(
            files,
            vec![
                b"./README.md".to_vec(),
                b"./docs/a[*]b[?][[]c[]].md".to_vec()
            ]
        );
        assert_eq!(batches, vec![vec![b"./line\nbreak.md".to_vec()]]);
    }

    /// A sandboxed audit stopped with Betterleaks's panic: the user's cache of its regular
    /// expression engine was there and refused the write.
    #[cfg(windows)]
    #[test]
    fn a_regex_cache_that_refuses_a_write_is_not_used() {
        let directory = tempfile::tempdir().expect("directory");
        let local = directory.path();
        assert!(regex_cache_takes_writes(local));
        let version = local.join("com.github.wasilibs").join("wazero-v0-windows");
        std::fs::create_dir_all(&version).expect("a cache");
        assert!(regex_cache_takes_writes(local));
        let icacls = |arguments: &[&str]| {
            let output = Command::new("icacls")
                .arg(&version)
                .args(arguments)
                .output()
                .expect("icacls");
            assert!(output.status.success(), "{output:?}");
        };
        // Everyone, by its identifier, which no language of Windows renames.
        icacls(&["/deny", "*S-1-1-0:(OI)(CI)(W)"]);
        let refused = regex_cache_takes_writes(local);
        icacls(&["/remove:d", "*S-1-1-0"]);
        assert!(!refused);
        assert!(regex_cache_takes_writes(local));
        let left = std::fs::read_dir(&version).expect("listing").count();
        assert_eq!(left, 0);
    }

    #[test]
    fn line_breaking_paths_are_batched_by_bytes() {
        let long = [b'x'; 8000];
        let mut names: Vec<Vec<u8>> = Vec::new();
        for index in 0..3u8 {
            let mut name = long.to_vec();
            name.extend_from_slice(&[b'\r', b'0' + index]);
            names.push(name);
        }
        let owned: Vec<GitPath> = names.into_iter().map(GitPath::new).collect();
        let borrowed: Vec<&GitPath> = owned.iter().collect();
        let (files, batches) = lychee_inputs(&borrowed);
        assert!(files.is_empty());
        // Two of 8068 bytes with room fit within 16 KiB; the third starts a batch.
        assert_eq!(batches.iter().map(Vec::len).collect::<Vec<_>>(), [2, 1]);
    }
}
