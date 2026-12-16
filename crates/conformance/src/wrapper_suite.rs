//! What the wrapper suite (`tests/wrappers.rs`) stands on: the shells of this platform
//! that run the native implementation's wrappers, and a tree on the pin layout whose pin
//! names a program the suite packed and serves from its own mirror.
//!
//! The suite runs every case under every shell its platform has: Git Bash, PowerShell 7
//! and Windows PowerShell 5.1 on Windows; dash, bash and PowerShell 7 on Linux;
//! `/bin/sh`, bash and PowerShell 7 on macOS. A shell the platform should have and the
//! machine lacks is a failure of each of its cases, never a skip.
//!
//! The pinned program is the suite's `wrapped-relkit`, which reports its arguments,
//! input and path, so a case sees exactly what the wrapper ran. Each tree has its own home, so the cache
//! a wrapper computes (`%LOCALAPPDATA%\relkit\bin`, `~/.cache/relkit/bin`,
//! `~/Library/Caches/relkit/bin`) is the tree's own, and its environment has no proxy.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime};

use crate::fixture::Scratch;
use crate::isolation;
use crate::mirror::{Mirror, Request};
use crate::pack::{self, Packed};
use crate::pin_layout::{
    self, PIN, PS1_WRAPPER, PS1_WRAPPER_SOURCE, SH_WRAPPER, SH_WRAPPER_SOURCE,
};

/// The longest a case waits for one wrapper run, to its end or to a step of it, such as
/// its download starting. The limit only stops a wrapper that hangs: on a hosted Windows
/// runner Windows PowerShell runs are far slower than the other shells', for a reason
/// not yet known, and there single runs, as well as one of twelve racing runs, have
/// taken longer than 120 s, and a run has not started its download within 60 s.
pub const RUN_LIMIT: Duration = Duration::from_secs(600);

/// How a shell runs a wrapper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A POSIX shell running `.github/relkit`.
    Sh,
    /// PowerShell running `.github/relkit.ps1` with `-File`.
    PowerShell,
}

/// One shell of this platform, found or not.
#[derive(Debug, Clone)]
pub struct Shell {
    /// The name a test carries: `git-bash`, `pwsh`, `windows-powershell`, `dash`,
    /// `bash`, `sh`.
    pub name: &'static str,
    pub kind: Kind,
    /// The executable, or why the machine has none that qualifies.
    pub program: Result<PathBuf, String>,
}

impl Shell {
    pub fn is_windows_powershell(&self) -> bool {
        self.name == "windows-powershell"
    }
}

/// The shells of this platform.
pub fn shells() -> &'static [Shell] {
    static SHELLS: OnceLock<Vec<Shell>> = OnceLock::new();
    SHELLS.get_or_init(discover)
}

fn discover() -> Vec<Shell> {
    let machine = std::env::var_os("PATH").unwrap_or_default();
    let pwsh = Shell {
        name: "pwsh",
        kind: Kind::PowerShell,
        program: powershell_7(&machine),
    };
    if cfg!(windows) {
        let git_bash = isolation::python_free_path(&std::env::temp_dir()).and_then(|path| {
            isolation::find("bash", &path)
                .ok_or_else(|| "no bash.exe beside Git for Windows".to_owned())
        });
        let windows_powershell = std::env::var_os("SYSTEMROOT")
            .map(|root| PathBuf::from(root).join("System32/WindowsPowerShell/v1.0/powershell.exe"))
            .filter(|path| path.is_file())
            .ok_or_else(|| "no Windows PowerShell in System32".to_owned())
            .and_then(|path| version_is(&path, "5.1").map(|()| path));
        vec![
            Shell {
                name: "git-bash",
                kind: Kind::Sh,
                program: git_bash,
            },
            pwsh,
            Shell {
                name: "windows-powershell",
                kind: Kind::PowerShell,
                program: windows_powershell,
            },
        ]
    } else {
        let found = |name: &str| {
            isolation::find(name, &machine).ok_or_else(|| format!("no {name} on PATH"))
        };
        let first = if cfg!(target_os = "macos") {
            Shell {
                name: "sh",
                kind: Kind::Sh,
                program: Ok(PathBuf::from("/bin/sh")),
            }
        } else {
            Shell {
                name: "dash",
                kind: Kind::Sh,
                program: found("dash"),
            }
        };
        vec![
            first,
            Shell {
                name: "bash",
                kind: Kind::Sh,
                program: found("bash"),
            },
            pwsh,
        ]
    }
}

fn powershell_7(machine: &std::ffi::OsStr) -> Result<PathBuf, String> {
    let installed = std::env::var_os("ProgramFiles")
        .map(|root| PathBuf::from(root).join("PowerShell/7/pwsh.exe"))
        .filter(|path| cfg!(windows) && path.is_file());
    let program = isolation::find("pwsh", machine)
        .or(installed)
        .ok_or_else(|| "no pwsh (PowerShell 7) on PATH".to_owned())?;
    version_is(&program, "7.")?;
    Ok(program)
}

/// Refuse unless the PowerShell at `program` reports a version starting with `prefix`.
fn version_is(program: &Path, prefix: &str) -> Result<(), String> {
    let output = Command::new(program)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$PSVersionTable.PSVersion.ToString()",
        ])
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("cannot run {}: {error}", program.display()))?;
    let version = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if version.starts_with(prefix) {
        Ok(())
    } else {
        Err(format!(
            "{} is PowerShell {version:?}, not {prefix}",
            program.display()
        ))
    }
}

/// What a tree's pin names besides the build for this host, and how its wrappers differ
/// from the native implementation's.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// The targets the pin names, each packed from `wrapped-relkit`; empty means this
    /// host's target alone.
    pub targets: Vec<String>,
    /// A directory between the scratch directory and the tree, such as one whose name
    /// is not ASCII.
    pub parent: Option<String>,
    /// Point both wrappers' musl loader glob into the scratch directory, where a case
    /// can create the loader: the only way to stand for a musl system on one that is not.
    pub movable_loader: bool,
}

/// A tree on the pin layout and the mirror serving its pin's archives.
pub struct Tree {
    pub scratch: Scratch,
    /// The repository's root, where a wrapper runs.
    pub root: PathBuf,
    pub mirror: Mirror,
    /// In the order of [`Options::targets`].
    pub packed: Vec<Packed>,
    /// The loader a case creates to stand for musl, with [`Options::movable_loader`].
    pub loader: PathBuf,
    /// Directories put first on `PATH`.
    pub path_first: Vec<PathBuf>,
    /// `PATH` after them: Git's tools and the system's, and no Python.
    path: OsString,
}

impl Tree {
    /// A tree whose pin names `program` packed for each target of `options`.
    pub fn new(program: &Path, options: Options) -> Result<Tree, String> {
        let scratch = Scratch::new()?;
        let path = isolation::python_free_path(&scratch.base)?;
        let mut root = scratch.base.clone();
        if let Some(parent) = &options.parent {
            root.push(parent);
        }
        root.push("repository");
        let mirror_directory = scratch.base.join("mirror");
        let targets = if options.targets.is_empty() {
            vec![pack::host_target()]
        } else {
            options.targets.clone()
        };
        let mut packed = Vec::new();
        for target in &targets {
            packed.push(pack::pack(program, target, &mirror_directory)?);
        }
        pack::write_sums(&mirror_directory, &packed)?;
        let mirror = Mirror::serve(&mirror_directory)
            .map_err(|error| format!("cannot start the release mirror: {error}"))?;
        let loader_directory = scratch.base.join("lib");
        let loader = loader_directory.join(format!("ld-musl-{}.so.1", std::env::consts::ARCH));
        let tree = Tree {
            scratch,
            root,
            mirror,
            packed,
            loader,
            path_first: Vec::new(),
            path,
        };
        let mut sh = pin_layout::wrapper(SH_WRAPPER_SOURCE)?;
        let mut ps1 = pin_layout::wrapper(PS1_WRAPPER_SOURCE)?;
        if options.movable_loader {
            let moved = format!("{}/ld-musl-", slashed(&loader_directory));
            sh = replace_once(&sh, "/lib/ld-musl-", &moved)?;
            ps1 = replace_once(&ps1, "/lib/ld-musl-", &moved)?;
        }
        tree.write(SH_WRAPPER, &sh)?;
        tree.write(PS1_WRAPPER, &ps1)?;
        let lines: Vec<String> = tree.packed.iter().map(Packed::asset_line).collect();
        tree.write_pin(&lines)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let path = tree.root.join(SH_WRAPPER);
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
                .map_err(|error| format!("cannot make {} executable: {error}", path.display()))?;
        }
        Ok(tree)
    }

    /// A tree whose pin names `program` for this host alone.
    pub fn host(program: &Path) -> Result<Tree, String> {
        Tree::new(program, Options::default())
    }

    /// The packed archive for this host: the first the pin names.
    pub fn archive(&self) -> &Packed {
        &self.packed[0]
    }

    /// Write `bytes` to `relative` below the tree's root.
    pub fn write(&self, relative: &str, bytes: &[u8]) -> Result<(), String> {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
        }
        std::fs::write(&path, bytes)
            .map_err(|error| format!("cannot write {}: {error}", path.display()))
    }

    /// Write the pin: its header, then `asset_lines`.
    pub fn write_pin(&self, asset_lines: &[String]) -> Result<(), String> {
        let mut text = format!(
            "# relkit pin: written by `relkit update`; review a change like code.\n\
             format 1\n\
             version {}\n\
             url https://example.invalid/release-kit/releases/download/v{}\n",
            pin_layout::VERSION,
            pin_layout::VERSION
        );
        for line in asset_lines {
            text.push_str(line);
            text.push('\n');
        }
        self.write(PIN, text.as_bytes())
    }

    /// The tree's cache of pinned builds, computed from its home as relkit computes it.
    pub fn cache(&self) -> PathBuf {
        isolation::binary_cache(&self.scratch.home)
    }

    /// The cache's staging directory.
    pub fn partial(&self) -> PathBuf {
        self.cache().join(".partial")
    }

    /// The entry the host's archive is published as.
    pub fn entry(&self) -> PathBuf {
        self.cache()
            .join(&self.archive().sha256)
            .join(pack::executable_name(&pack::host_target()))
    }

    /// Every request the mirror answered, as `GET <file> <status>`.
    pub fn requests(&self) -> Vec<String> {
        self.mirror
            .requests()
            .into_iter()
            .map(
                |Request {
                     method,
                     file,
                     status,
                 }| format!("{method} {file} {status}"),
            )
            .collect()
    }

    /// The environment a wrapper runs in: the scratch environment, the mirror as
    /// `RELKIT_DOWNLOAD_URL`, `PATH` with Git's tools and no Python, and `changes`
    /// applied last, a `None` value removing the variable.
    pub fn environment(
        &self,
        changes: &[(&str, Option<&str>)],
    ) -> Result<Vec<(OsString, OsString)>, String> {
        let mut environment = self.scratch.environment().to_vec();
        let mut path: Vec<PathBuf> = self.path_first.clone();
        path.extend(std::env::split_paths(&self.path));
        let path =
            std::env::join_paths(path).map_err(|error| format!("cannot join a PATH: {error}"))?;
        isolation::with_path(&mut environment, path);
        let mut set = |name: &str, value: Option<OsString>| {
            environment.retain(|(existing, _)| !existing.eq_ignore_ascii_case(name));
            if let Some(value) = value {
                environment.push((name.into(), value));
            }
        };
        set("RELKIT_DOWNLOAD_URL", Some(self.mirror.url().into()));
        for (name, value) in changes {
            set(name, value.map(OsString::from));
        }
        Ok(environment)
    }

    pub fn shell_command(
        &self,
        shell: &Shell,
        changes: &[(&str, Option<&str>)],
    ) -> Result<Command, String> {
        let program = shell.program.clone()?;
        let mut command = Command::new(&program);
        command
            .current_dir(&self.root)
            .env_clear()
            .envs(self.environment(changes)?)
            .env("WRAPPER_SHELL", slashed(&program));
        if shell.kind == Kind::PowerShell {
            command.args(["-NoProfile", "-NonInteractive"]);
            if cfg!(windows) {
                command.args(["-ExecutionPolicy", "Bypass"]);
            }
        }
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        Ok(command)
    }

    /// The command that runs the wrapper of `shell`'s kind with `arguments`, from the
    /// tree's root; the wrapper is named by its path relative to the root, or by its
    /// absolute path with `absolute`.
    pub fn command(
        &self,
        shell: &Shell,
        arguments: &[&str],
        changes: &[(&str, Option<&str>)],
        absolute: bool,
    ) -> Result<Command, String> {
        let named = |relative: &str| {
            if absolute {
                slashed(&self.root.join(relative))
            } else {
                relative.to_owned()
            }
        };
        let mut command = self.shell_command(shell, changes)?;
        match shell.kind {
            // A Windows program starting Git Bash hands it one command line, which the
            // MSYS runtime splits by rules of its own, not the C runtime's that Rust
            // quotes for: `q"x` would not arrive as one argument. So Git Bash first
            // reads the arguments from a script, as a user's shell holds them, and the
            // wrapper starts from there.
            Kind::Sh if cfg!(windows) => {
                let quoted: Vec<String> = std::iter::once(named(SH_WRAPPER))
                    .chain(arguments.iter().map(|argument| (*argument).to_owned()))
                    .map(|argument| format!("'{}'", argument.replace('\'', "'\\''")))
                    .collect();
                static DRIVERS: std::sync::atomic::AtomicUsize =
                    std::sync::atomic::AtomicUsize::new(0);
                let number = DRIVERS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let driver = self.scratch.base.join(format!("driver-{number}.sh"));
                let text = format!("exec \"$WRAPPER_SHELL\" {}\n", quoted.join(" "));
                std::fs::write(&driver, text)
                    .map_err(|error| format!("cannot write {}: {error}", driver.display()))?;
                command.arg(slashed(&driver));
            }
            Kind::Sh => {
                command.arg(named(SH_WRAPPER)).args(arguments);
            }
            Kind::PowerShell => {
                command.arg("-File").arg(named(PS1_WRAPPER)).args(arguments);
            }
        }
        Ok(command)
    }

    /// Run the wrapper to its end, `stdin` on its standard input.
    pub fn run(
        &self,
        shell: &Shell,
        arguments: &[&str],
        changes: &[(&str, Option<&str>)],
        stdin: &[u8],
    ) -> Result<Run, String> {
        self.run_command(self.command(shell, arguments, changes, false)?, stdin)
    }

    /// Run `command`, one of [`Tree::command`]'s, to its end.
    pub fn run_command(&self, command: Command, stdin: &[u8]) -> Result<Run, String> {
        Running::start(command, stdin)?.finish()
    }

    /// Start the wrapper with empty input, to [`Running::finish`] later.
    pub fn spawn_capturing(&self, shell: &Shell, arguments: &[&str]) -> Result<Running, String> {
        Running::start(self.command(shell, arguments, &[], false)?, b"")
    }

    /// Start the wrapper without waiting for it, its output discarded.
    pub fn spawn(
        &self,
        shell: &Shell,
        arguments: &[&str],
        changes: &[(&str, Option<&str>)],
    ) -> Result<Child, String> {
        self.command(shell, arguments, changes, false)?
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("cannot start the wrapper: {error}"))
    }

    /// Take `tool` off the tree's `PATH`, which off Windows is one directory of links.
    #[cfg(unix)]
    pub fn remove_tool(&self, tool: &str) -> Result<(), String> {
        let link = PathBuf::from(&self.path).join(tool);
        std::fs::remove_file(&link)
            .map_err(|error| format!("cannot remove {}: {error}", link.display()))
    }

    /// The entries of the cache's staging directory, by name.
    pub fn staged(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.partial())
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }
}

impl Drop for Tree {
    /// Remove the scratch tree, trying again for a while: on Windows an executable just
    /// published or just ended can stay open a moment longer (a scanner reading it, a
    /// process handle not yet closed), and the scratch directory's own removal tries once.
    fn drop(&mut self) {
        let base = &self.scratch.base;
        for _ in 0..50 {
            if std::fs::remove_dir_all(base).is_ok() || !base.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// A wrapper started with its streams captured.
pub struct Running {
    child: Child,
    started: Instant,
    writer: std::thread::JoinHandle<()>,
    stdout: std::thread::JoinHandle<Vec<u8>>,
    stderr: std::thread::JoinHandle<Vec<u8>>,
}

impl Running {
    fn start(mut command: Command, stdin: &[u8]) -> Result<Running, String> {
        let started = Instant::now();
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("cannot start the wrapper: {error}"))?;
        let input = stdin.to_vec();
        let mut pipe = child.stdin.take().expect("stdin is piped");
        // A wrapper may exit without reading its input; that is its answer.
        let writer = std::thread::spawn(move || {
            let _ = pipe.write_all(&input);
        });
        let stdout = drain(child.stdout.take().expect("stdout is piped"));
        let stderr = drain(child.stderr.take().expect("stderr is piped"));
        Ok(Running {
            child,
            started,
            writer,
            stdout,
            stderr,
        })
    }

    /// Wait for the wrapper, for at most [`RUN_LIMIT`] from its start.
    pub fn finish(self) -> Result<Run, String> {
        self.finish_within(RUN_LIMIT)
    }

    /// Wait for the wrapper, for at most `limit` from its start.
    pub fn finish_within(mut self, limit: Duration) -> Result<Run, String> {
        let deadline = self.started + limit;
        let status = loop {
            if let Some(status) = self
                .child
                .try_wait()
                .map_err(|error| format!("cannot wait: {error}"))?
            {
                break status;
            }
            if Instant::now() > deadline {
                kill_tree(&mut self.child);
                return Err(format!("the wrapper ran longer than {} s", limit.as_secs()));
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let elapsed = self.started.elapsed();
        let _ = self.writer.join();
        #[cfg(unix)]
        let signal = std::os::unix::process::ExitStatusExt::signal(&status);
        #[cfg(not(unix))]
        let signal = None;
        Ok(Run {
            code: status.code(),
            signal,
            stdout: self.stdout.join().unwrap_or_default(),
            stderr: without_msys_tmp_warning(self.stderr.join().unwrap_or_default()),
            elapsed,
        })
    }
}

/// Standard error without the line Git Bash prints when its `/tmp` is gone.
///
/// The MSYS runtime mounts `/tmp` once for all MSYS processes alive together, at the
/// `TMP` of the first of them, not at each one's own. While tests run side by side,
/// that can be another test's scratch directory, removed when that test ends; each
/// bash started after that warns `bash.exe: warning: could not find /tmp, please
/// create!` before the wrapper runs. The line is the shell's, not the wrapper's.
fn without_msys_tmp_warning(stderr: Vec<u8>) -> Vec<u8> {
    const WARNING: &[u8] = b": warning: could not find /tmp, please create!";
    if !cfg!(windows) {
        return stderr;
    }
    stderr
        .split_inclusive(|byte| *byte == b'\n')
        .filter(|line| !line.trim_ascii_end().ends_with(WARNING))
        .flatten()
        .copied()
        .collect()
}

/// One finished run of a wrapper.
#[derive(Debug)]
pub struct Run {
    pub code: Option<i32>,
    /// The signal that ended the run, off Windows, when one did.
    pub signal: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub elapsed: Duration,
}

impl Run {
    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    pub fn stderr_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr).into_owned()
    }

    /// What `wrapped-relkit` reported on standard output.
    pub fn report(&self) -> Result<serde_json::Value, String> {
        let text = self.stdout_text();
        serde_json::from_str(text.trim()).map_err(|error| {
            format!("standard output is not the wrapped relkit's report ({error}): {self}")
        })
    }

    /// Refuse unless this is a wrapper's own refusal: exit 3, nothing on standard output
    /// (no JSON envelope under `--json`), and standard error starting `relkit wrapper:`
    /// and containing each of `phrases`.
    pub fn refused(&self, phrases: &[&str]) -> Result<(), String> {
        let stderr = self.stderr_text();
        if self.code != Some(3)
            || !self.stdout.is_empty()
            || !stderr.starts_with("relkit wrapper: ")
        {
            return Err(format!("not a wrapper's refusal: {self}"));
        }
        for phrase in phrases {
            if !stderr.contains(phrase) {
                return Err(format!("the refusal does not say {phrase:?}: {self}"));
            }
        }
        Ok(())
    }
}

impl std::fmt::Display for Run {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ended = match self.signal {
            Some(signal) => format!("signal {signal}"),
            None => format!("exit {:?}", self.code),
        };
        write!(
            formatter,
            "{ended} after {:.1} s, stdout {:?}, stderr {:?}",
            self.elapsed.as_secs_f64(),
            self.stdout_text(),
            self.stderr_text()
        )
    }
}

fn drain(mut stream: impl Read + Send + 'static) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stream.read_to_end(&mut bytes);
        bytes
    })
}

/// Kill `child` and every process it started, as a cancelled job is: nothing it would
/// run on its way out runs.
pub fn kill_tree(child: &mut Child) {
    let pid = child.id().to_string();
    if cfg!(windows) {
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    } else {
        // The child leads its own process group (see [`Tree::command`]).
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{pid}")])
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Set the modification time of `path`, a file or a directory, to `age` ago.
pub fn age(path: &Path, age: Duration) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("cannot age {}: {error}", path.display());
    let mut options = std::fs::OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_WRITE_ATTRIBUTES, and FILE_FLAG_BACKUP_SEMANTICS, without which Windows
        // opens no directory.
        options.access_mode(0x100).custom_flags(0x0200_0000);
    }
    #[cfg(not(windows))]
    options.read(true);
    let file = options.open(path).map_err(failed)?;
    let time = SystemTime::now() - age;
    file.set_modified(time).map_err(failed)
}

/// `path` with `/` between its parts, as sh and PowerShell both read it.
pub fn slashed(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

fn replace_once(bytes: &[u8], from: &str, to: &str) -> Result<Vec<u8>, String> {
    let text =
        String::from_utf8(bytes.to_vec()).map_err(|_| "a wrapper is not UTF-8".to_owned())?;
    if text.matches(from).count() != 1 {
        return Err(format!("a wrapper does not hold {from:?} exactly once"));
    }
    Ok(text.replacen(from, to, 1).into_bytes())
}

/// A local address nothing listens on: connecting to it is refused at once.
pub fn refused_address() -> Result<String, String> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))
        .map_err(|error| format!("cannot find a free port: {error}"))?;
    let address = listener
        .local_addr()
        .map_err(|error| format!("no local address: {error}"))?;
    drop(listener);
    Ok(format!("http://{address}"))
}

/// Wait until `condition` holds, for at most `limit`.
pub fn wait_for(
    limit: Duration,
    what: &str,
    mut condition: impl FnMut() -> bool,
) -> Result<(), String> {
    let started = Instant::now();
    while !condition() {
        if started.elapsed() > limit {
            return Err(format!(
                "{what} did not happen within {} s",
                limit.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::without_msys_tmp_warning;

    #[test]
    #[cfg(windows)]
    fn git_bash_warnings_about_a_missing_tmp_are_not_the_wrappers() {
        let stderr = b"bash.exe: warning: could not find /tmp, please create!\r\n\
bash.exe: warning: could not find /tmp, please create!\n\
relkit wrapper: no pin beside the wrapper: /tmp/x\n";
        assert_eq!(
            without_msys_tmp_warning(stderr.to_vec()),
            b"relkit wrapper: no pin beside the wrapper: /tmp/x\n"
        );
    }

    #[test]
    fn other_lines_are_kept_as_they_are() {
        let stderr = b"relkit wrapper: could not find /tmp, please create!\nlast";
        assert_eq!(without_msys_tmp_warning(stderr.to_vec()), stderr);
    }
}
