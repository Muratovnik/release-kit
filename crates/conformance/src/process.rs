//! Run one process with a clean environment, optional input and a deadline.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A command that runs longer than this is stopped and the case fails.
const DEADLINE: Duration = Duration::from_secs(300);

pub struct Output {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

pub fn run<S: AsRef<std::ffi::OsStr>>(
    program: &Path,
    arguments: &[S],
    directory: &Path,
    environment: &[(OsString, OsString)],
    stdin: Option<&str>,
) -> Result<Output, String> {
    run_until(program, arguments, directory, environment, stdin, DEADLINE)
}

/// [`run`] with its own deadline, for commands that legitimately take longer.
pub fn run_until<S: AsRef<std::ffi::OsStr>>(
    program: &Path,
    arguments: &[S],
    directory: &Path,
    environment: &[(OsString, OsString)],
    stdin: Option<&str>,
    deadline: Duration,
) -> Result<Output, String> {
    let mut child = Command::new(program)
        .args(arguments)
        .current_dir(directory)
        .env_clear()
        .envs(environment.iter().map(|(name, value)| (name, value)))
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("cannot start {}: {error}", program.display()))?;
    let writer = stdin.map(|text| {
        let mut pipe = child.stdin.take().expect("stdin is piped");
        let text = text.to_owned();
        // A command may exit without reading its input; that is its answer, not ours.
        std::thread::spawn(move || {
            let _ = pipe.write_all(text.as_bytes());
        })
    });
    let stdout = drain(child.stdout.take().expect("stdout is piped"));
    let stderr = drain(child.stderr.take().expect("stderr is piped"));
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            break status;
        }
        if started.elapsed() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "{} did not finish within {} seconds and was stopped",
                program.display(),
                deadline.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    if let Some(writer) = writer {
        let _ = writer.join();
    }
    let stdout = stdout.join().expect("reader thread")?;
    let stderr = stderr.join().expect("reader thread")?;
    let code = status
        .code()
        .ok_or_else(|| format!("{} ended without an exit code: {status}", program.display()))?;
    Ok(Output {
        code,
        stdout,
        stderr,
    })
}

fn drain(
    mut stream: impl Read + Send + 'static,
) -> std::thread::JoinHandle<Result<String, String>> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stream
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        String::from_utf8(bytes).map_err(|_| "output is not UTF-8".to_owned())
    })
}
