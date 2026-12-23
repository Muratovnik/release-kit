//! Run one process with a clean environment, optional input and a deadline.

use std::ffi::OsString;
use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// A command that runs longer than this is stopped and the case fails. The limit only
/// stops a command that hangs, so it leaves room for a busy machine: a release run that
/// takes 10 s alone has taken 88 s among other work, and with two suites side by side
/// some have passed 300 s without hanging.
const DEADLINE: Duration = Duration::from_secs(900);
/// The end of a stopped command's standard error a failure shows, in characters.
const SHOWN: usize = 2000;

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

/// [`run`] with its own deadline. A command stopped at it fails with the end of what it
/// had written to standard error: relkit dates its stage lines there, which tells the
/// step it hung in from a slow run.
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
    let (stdout, _) = drain(child.stdout.take().expect("stdout is piped"));
    let (stderr, written) = drain(child.stderr.take().expect("stderr is piped"));
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            break status;
        }
        if started.elapsed() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            // Not joined: a process the command left behind may still hold the pipe.
            let written = written.lock().unwrap_or_else(PoisonError::into_inner);
            let written = String::from_utf8_lossy(&written);
            let from = written.char_indices().rev().nth(SHOWN - 1);
            return Err(format!(
                "{} did not finish within {} seconds and was stopped; the end of its standard \
                 error:\n{}",
                program.display(),
                deadline.as_secs(),
                &written[from.map_or(0, |(index, _)| index)..]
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

type Drained = std::thread::JoinHandle<Result<String, String>>;

/// Read `stream` to its end on a thread of its own; beside its text, the bytes read so far.
fn drain(mut stream: impl Read + Send + 'static) -> (Drained, Arc<Mutex<Vec<u8>>>) {
    let read = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&read);
    let thread = std::thread::spawn(move || {
        let lock = || kept.lock().unwrap_or_else(PoisonError::into_inner);
        let mut buffer = [0; 16 * 1024];
        loop {
            match stream.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => lock().extend_from_slice(&buffer[..count]),
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(error.to_string()),
            }
        }
        let bytes = lock().clone();
        String::from_utf8(bytes).map_err(|_| "output is not UTF-8".to_owned())
    });
    (thread, read)
}

#[cfg(test)]
mod tests {
    use super::*;

    const HANGS: &str = "CONFORMANCE_TEST_HANGS";

    /// The child of the test below, this executable again: it says what it is at and hangs.
    #[test]
    fn hangs_when_asked() {
        if std::env::var_os(HANGS).is_some() {
            eprintln!("stage smoke: start");
            std::thread::sleep(Duration::from_secs(120));
        }
    }

    #[test]
    fn a_command_that_hangs_is_stopped_at_its_deadline_and_shows_where_it_hung() {
        let program = std::env::current_exe().expect("this executable");
        let mut environment: Vec<_> = std::env::vars_os().collect();
        environment.push((HANGS.into(), "1".into()));
        let started = Instant::now();
        let problem = run_until(
            &program,
            &["--exact", "process::tests::hangs_when_asked", "--nocapture"],
            Path::new("."),
            &environment,
            None,
            Duration::from_secs(3),
        )
        .err()
        .expect("stopped");
        assert!(started.elapsed() < Duration::from_secs(60));
        assert!(
            problem.contains("did not finish within 3 seconds and was stopped"),
            "{problem}"
        );
        assert!(problem.contains("stage smoke: start"), "{problem}");
    }
}
