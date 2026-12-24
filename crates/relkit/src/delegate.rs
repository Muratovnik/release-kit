//! The installed relkit's first decision: run itself, or hand the whole invocation to
//! the build the repository pins.
//!
//! A repository on the pin layout has decided which relkit judges it: its hooks and CI
//! run the build `.github/relkit.pin` names, through the wrappers. An installed relkit
//! answering with its own version would give that repository a second, possibly
//! different verdict. So these rules are applied in order, and the first that fits wins:
//!
//! 1. A build running from the binary cache ([`crate::binary_cache`]) is a pinned build:
//!    it runs itself and never hands on. Its path decides, not an environment variable,
//!    so nothing of the answer reaches the processes it starts.
//! 2. `RELKIT_DELEGATE=0` runs itself, for example to audit a checkout whose pin is not
//!    trusted.
//! 3. `update` runs itself: it moves a repository to another build and is not served by
//!    the build it replaces.
//! 4. A repository with `.github/relkit.pin` gets the build the pin names for this system
//!    in the cache, by the wrappers' rules: the download from the pin's `url` or from
//!    `RELKIT_DOWNLOAD_URL`, three attempts, the size and then the digest checked, a
//!    staging directory of its own below `.partial/`, and publication that never writes
//!    over an entry; an archive the cache `RELKIT_PINNED_CACHE` names keeps instead of a
//!    download, and no download at all with `--no-download`. That build then runs with the same arguments, standard streams and
//!    environment: on Unix in place of this process, on Windows as a child in a job
//!    object whose exit code becomes this process's. A failure at this level exits 3
//!    with a message starting `relkit wrapper:` and nothing on standard output, as a
//!    wrapper's does: relkit itself has not run.
//! 5. Without a pin, in a tree on the zipapp layout or one without release-kit, it runs
//!    itself. It never starts the Python zipapp: `python .github/relkit.pyz` runs that.
//!
//! A build outside the cache always hands on, even one of the pinned version: only the
//! pinned archive's digest says which bytes the repository chose.
//!
//! The repository is the one the invocation names with `--root`, else the one the
//! working directory is in, at its top as `git rev-parse --show-toplevel` gives it.
//! Without `--root` the pinned build runs from that top, as the hooks run it, because
//! every command takes `.` as its repository and a subdirectory is not one.
//!
//! Git is asked for that top only when a walk up from the repository the invocation
//! names cannot rule out a pin ([`walk`]): starting Git would otherwise be most of what
//! a short command costs in a repository without one.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Duration;

use crate::binary_cache::{self, PINNED_CACHE, Staging};
pub use crate::engines::download::ATTEMPTS;
use crate::engines::download::{self, Failure, Network, Received};
use crate::git;
use crate::pin::{self, Asset, Layout, Pin};
use crate::process::{self, Cancel};
use crate::wrappers::{self, Host};

mod walk;

/// The variable that keeps the installed relkit when it is `0`.
pub const ENVIRONMENT: &str = "RELKIT_DELEGATE";
/// A mirror of the release's downloads, replacing the pin's `url`.
pub const DOWNLOAD_URL: &str = "RELKIT_DOWNLOAD_URL";
/// The prefix of every message of a failure before the pinned build runs.
pub const PREFIX: &str = "relkit wrapper:";
/// The exit code of such a failure.
pub const EXIT: u8 = 3;

/// How long the lookup of the repository's top may take, as the reference allows it.
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(30);
/// What a run killed this long ago left in `.partial/` is removed on a miss.
const STALE: Duration = Duration::from_secs(24 * 60 * 60);

/// Why relkit runs itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Itself {
    /// Rule 1: this is a pinned build.
    Pinned,
    /// Rule 2: `RELKIT_DELEGATE=0`.
    Disabled,
    /// Rule 3: the command is `update`.
    Update,
    /// Rule 5: the repository has no pin, or there is no repository.
    Unpinned,
}

/// What an invocation does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Itself(Itself),
    /// Rule 4: hand the invocation to the build the pin at `top` names, run in `cwd`, or
    /// in this process's working directory when it is `None`.
    Delegate {
        top: PathBuf,
        cwd: Option<PathBuf>,
    },
}

/// What the decision reads about this process and its surroundings.
pub trait Facts {
    /// Whether this process runs an entry of the binary cache.
    fn running_from_cache(&self) -> bool;
    fn variable(&self, name: &str) -> Option<OsString>;
    /// Whether a pin may decide for the repository `directory` is in, so that its top has
    /// to be looked up: false when no tree there can hold one.
    fn may_be_pinned(&self, directory: &Path) -> bool;
    /// The top of the Git working tree `directory` is in, if it is in one.
    fn top(&self, directory: &Path) -> Option<PathBuf>;
}

/// This process and the system it runs on.
struct Here;

impl Facts for Here {
    fn running_from_cache(&self) -> bool {
        binary_cache::running_from_cache()
    }

    fn variable(&self, name: &str) -> Option<OsString> {
        std::env::var_os(name)
    }

    fn may_be_pinned(&self, directory: &Path) -> bool {
        walk::may_be_pinned(directory, &|name| self.variable(name))
    }

    fn top(&self, directory: &Path) -> Option<PathBuf> {
        top(directory)
    }
}

/// Decide what the invocation `arguments`, the program name first, does. An error is a
/// failure at the level of rule 4, such as a pin that is not a file.
pub fn decide(arguments: &[OsString], facts: &impl Facts) -> Result<Decision, String> {
    if facts.running_from_cache() {
        return Ok(Decision::Itself(Itself::Pinned));
    }
    if facts.variable(ENVIRONMENT).as_deref() == Some(OsStr::new("0")) {
        return Ok(Decision::Itself(Itself::Disabled));
    }
    let options = options(arguments);
    if command(options) == Some(OsStr::new("update")) {
        return Ok(Decision::Itself(Itself::Update));
    }
    let root = root_argument(options);
    let start = Path::new(root.unwrap_or(OsStr::new(".")));
    if !facts.may_be_pinned(start) {
        return Ok(Decision::Itself(Itself::Unpinned));
    }
    let Some(top) = facts.top(start) else {
        return Ok(Decision::Itself(Itself::Unpinned));
    };
    match pin::layout(&top).map_err(|fault| fault.to_string())? {
        Layout::Pin => Ok(Decision::Delegate {
            cwd: root.is_none().then(|| top.clone()),
            top,
        }),
        Layout::Zipapp | Layout::Neither => Ok(Decision::Itself(Itself::Unpinned)),
    }
}

/// The arguments after the program name and before a `--`.
fn options(arguments: &[OsString]) -> &[OsString] {
    let after = arguments.get(1..).unwrap_or_default();
    match after.iter().position(|argument| argument == "--") {
        Some(end) => &after[..end],
        None => after,
    }
}

/// The command an invocation names: its first argument that is not an option.
fn command(options: &[OsString]) -> Option<&OsStr> {
    options
        .iter()
        .find(|argument| !argument.as_encoded_bytes().starts_with(b"-"))
        .map(OsString::as_os_str)
}

/// The repository an invocation names with `--root VALUE` or `--root=VALUE`: the last,
/// as the command line itself takes it.
pub fn root_argument(options: &[OsString]) -> Option<&OsStr> {
    let mut found = None;
    let mut arguments = options.iter();
    while let Some(argument) = arguments.next() {
        if argument == "--root" {
            match arguments.next() {
                Some(value) => found = Some(value.as_os_str()),
                None => break,
            }
        } else if let Some(value) = argument.as_encoded_bytes().strip_prefix(b"--root=") {
            // SAFETY: the bytes follow an ASCII prefix of bytes that came from an
            // `OsStr`, so they are a valid encoding of an `OsStr` themselves.
            found = Some(unsafe { OsStr::from_encoded_bytes_unchecked(value) });
        }
    }
    found
}

/// The top of the Git working tree `directory` is in: none when Git cannot run there,
/// `directory` does not exist or is in no working tree. relkit then runs itself and
/// reports that as it would.
pub fn top(directory: &Path) -> Option<PathBuf> {
    let output = git::run_bounded(
        git::command(directory, &["rev-parse", "--show-toplevel"]),
        None,
        LOOKUP_TIMEOUT,
        process::interrupts(),
        |_| String::new(),
    )
    .ok()?;
    if !output.success() {
        return None;
    }
    let mut bytes = output.stdout;
    while bytes
        .last()
        .is_some_and(|byte| matches!(byte, b'\n' | b'\r'))
    {
        bytes.pop();
    }
    if bytes.is_empty() {
        return None;
    }
    #[cfg(unix)]
    let path = PathBuf::from(<OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(&bytes));
    #[cfg(not(unix))]
    let path = PathBuf::from(String::from_utf8(bytes).ok()?);
    Some(path)
}

/// Apply the rules to this process's invocation `arguments`. `None` means relkit runs
/// itself; otherwise the invocation was handed on and this is its exit code, or the
/// handing on failed.
pub fn run(arguments: &[OsString]) -> Option<ExitCode> {
    let (top, cwd) = match decide(arguments, &Here) {
        Ok(Decision::Itself(_)) => return None,
        Ok(Decision::Delegate { top, cwd }) => (top, cwd),
        Err(message) => return Some(refuse(&message)),
    };
    let entry = match provision(&top, downloads(arguments)) {
        Ok(entry) => entry,
        Err(message) => return Some(refuse(&message)),
    };
    Some(hand_over(
        &entry,
        delegated(&entry, arguments, cwd.as_deref()),
    ))
}

/// Whether the invocation lets relkit download: `--no-download` covers the pinned build
/// as it covers what that build would fetch.
fn downloads(arguments: &[OsString]) -> bool {
    !options(arguments)
        .iter()
        .any(|argument| argument == "--no-download")
}

fn refuse(message: &str) -> ExitCode {
    eprintln!("{PREFIX} {message}");
    ExitCode::from(EXIT)
}

/// The command that runs the pinned build `entry` for `arguments`: the same arguments
/// and nothing set in its environment, which it inherits whole.
pub fn delegated(entry: &Path, arguments: &[OsString], cwd: Option<&Path>) -> Command {
    let mut command = Command::new(entry);
    command.args(arguments.iter().skip(1));
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    command
}

/// The cache entry of the build the pin at `top` names for this system. When the cache
/// does not hold it, it is published first, from the archive another cache keeps or,
/// when `downloads` allows it, from a download.
pub fn provision(top: &Path, downloads: bool) -> Result<PathBuf, String> {
    let bytes = std::fs::read(top.join(pin::PIN_PATH))
        .map_err(|error| format!("cannot read {}: {error}", pin::PIN_PATH))?;
    let pin = pin::parse(&bytes).map_err(|error| format!("{}: {error}", pin::PIN_PATH))?;
    let asset = wrappers::select(&pin, &Host::current())?;
    let root = binary_cache::root().map_err(|fault| fault.to_string())?;
    let entry = binary_cache::entry(&root, &asset.sha256);
    if entry.is_file() {
        return Ok(entry);
    }
    let shared = binary_cache::shared_archive(std::env::var_os(PINNED_CACHE), asset);
    if shared.is_none() && !downloads {
        let elsewhere = match std::env::var_os(PINNED_CACHE) {
            Some(value) if !value.is_empty() => {
                format!(", nor its {} in {PINNED_CACHE}", asset.file)
            }
            _ => String::new(),
        };
        return Err(format!(
            "relkit {} is not in the cache {}{elsewhere}, and --no-download forbids \
             downloading it; run it once without --no-download, or name a cache that keeps \
             {} in {PINNED_CACHE}",
            pin.version,
            root.display(),
            asset.file
        ));
    }
    binary_cache::sweep_stale(&root, STALE);
    let staging = Staging::create(&root).map_err(|fault| fault.to_string())?;
    let archive = staging.path().join(&asset.file);
    match shared {
        // A file there that is not the pinned one is a reason to stop, not to download.
        Some(shared) => {
            std::fs::copy(&shared, &archive)
                .map_err(|_| format!("cannot read {} of {PINNED_CACHE}", shared.display()))?;
            binary_cache::verify(&archive, asset).map_err(|fault| {
                format!(
                    "{PINNED_CACHE} does not hold the pinned relkit {}: {fault}",
                    pin.version
                )
            })?;
        }
        None => download(&pin, asset, &archive, process::interrupts())?,
    }
    let staged = staging
        .extract(&archive, asset)
        .map_err(|fault| fault.to_string())?;
    staging.keep(&archive, &root, asset);
    let published = staging
        .publish(&staged, &root, &asset.sha256)
        .map_err(|fault| fault.to_string())?;
    Ok(published.path().to_owned())
}

/// Download `asset` of `pin` as `archive` and check it, in up to three attempts with a
/// pause of one and then two seconds between them. Neither the address nor what the
/// network said about it is shown: either may carry a user name and password.
fn download(pin: &Pin, asset: &Asset, archive: &Path, cancel: &Cancel) -> Result<(), String> {
    let mirror = std::env::var_os(DOWNLOAD_URL).filter(|value| !value.is_empty());
    let (base, source) = match &mirror {
        Some(value) => (
            value.to_string_lossy().into_owned(),
            DOWNLOAD_URL.to_owned(),
        ),
        None => (pin.url.clone(), format!("the url of {}", pin::PIN_PATH)),
    };
    let address = format!("{}/{}", base.strip_suffix('/').unwrap_or(&base), asset.file);
    let network = Network::from_env().allowing_http();
    let check = |path: &Path| binary_cache::verify(path, asset).map_err(|fault| fault.to_string());
    match attempts(&network, &address, archive, check, cancel) {
        Ok(()) => Ok(()),
        Err(None) => Err(format!("interrupted while downloading {}", asset.file)),
        Err(Some(problem)) => Err(format!(
            "could not download {} of relkit {} from {source} after {ATTEMPTS} attempts: \
             {problem}",
            asset.file, pin.version
        )),
    }
}

/// Download `address` as `destination` and check it with `check`, in up to three
/// attempts with a pause of one and then two seconds between them. `Err(None)` is an
/// interruption, `Err(Some(problem))` the last attempt's problem, which names neither the
/// address nor what the network said about it: either may carry a user name and
/// password. Nothing is shown of an attempt another follows.
pub fn attempts(
    network: &Network,
    address: &str,
    destination: &Path,
    check: impl Fn(&Path) -> Result<(), String>,
    cancel: &Cancel,
) -> Result<(), Option<String>> {
    download::retried(
        cancel,
        |_| fetch(network, address, destination, &check, cancel),
        |_, _| {},
    )
}

/// One attempt: the download, then `check`, such as the size and then the digest.
/// `Err(None)` is an interruption.
fn fetch(
    network: &Network,
    address: &str,
    destination: &Path,
    check: &impl Fn(&Path) -> Result<(), String>,
    cancel: &Cancel,
) -> Result<(), Option<String>> {
    let mut file = File::create(destination)
        .map_err(|error| Some(format!("cannot write {}: {error}", destination.display())))?;
    network
        .transfer(address, &mut file, &mut Received::default(), cancel)
        .map_err(|failure| match failure {
            Failure::Network(error) => Some(download::reason(&error)),
            Failure::Store(error) => {
                Some(format!("cannot write {}: {error}", destination.display()))
            }
            Failure::Interrupted => None,
        })?;
    drop(file);
    check(destination).map_err(Some)
}

/// Run `command` in place of this process. Only a failure to start it returns.
#[cfg(unix)]
fn hand_over(entry: &Path, mut command: Command) -> ExitCode {
    use std::os::unix::process::CommandExt;
    let error = command.exec();
    refuse(&format!("cannot run {}: {error}", entry.display()))
}

/// Run `command` as a child in a job object and end this process with its exit code,
/// all 32 bits of it. The child shares this console: a Ctrl-C reaches it, and it decides
/// how to stop, while this process only waits. Should this process end first, the job's
/// last handle closes and the child ends with it.
#[cfg(windows)]
fn hand_over(entry: &Path, command: Command) -> ExitCode {
    // The handler keeps a Ctrl-C from ending this process before the child has.
    let _ = process::interrupts();
    match run_contained(command) {
        Ok(code) => std::process::exit(code),
        Err(error) => refuse(&format!("cannot run {}: {error}", entry.display())),
    }
}

/// Start `command` with this process's standard streams and console in a job object
/// that ends with this process, and wait for it: its exit code as `ExitProcess` takes it.
#[cfg(windows)]
pub fn run_contained(command: Command) -> std::io::Result<i32> {
    let mut child = process::start_taking_ctrl_c(command)?;
    // The leader alone is waited for; dropping the child then ends whatever it left
    // running in the job.
    let status = process::leader(&mut child).wait()?;
    Ok(status.code().unwrap_or(1))
}

#[cfg(test)]
mod tests;
