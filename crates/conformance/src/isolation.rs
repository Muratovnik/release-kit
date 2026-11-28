//! What a case can isolate beyond the scratch environment: a `PATH` on which no Python
//! can be found, and the per-user cache of pinned relkit builds.
//!
//! The scratch environment already gives every case its own Git configuration
//! (`GIT_CONFIG_GLOBAL` in the scratch home, `GIT_CONFIG_NOSYSTEM=1`) and its own home,
//! `LOCALAPPDATA` included, so the binary cache a relkit or a wrapper computes there is
//! the case's own; [`binary_cache`] names it.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use crate::process;

/// The names a Python interpreter is started by.
pub const PYTHON_NAMES: [&str; 3] = ["python", "python3", "py"];

/// The tools a hook, a wrapper or a release command may run on a Unix system, linked
/// into the case's own `PATH` directory when the machine has them. Python is not one.
const UNIX_TOOLS: &[&str] = &[
    "awk",
    "basename",
    "bash",
    "cat",
    "chmod",
    "cp",
    "curl",
    "cut",
    "dash",
    "date",
    "dirname",
    "env",
    "find",
    "git",
    "grep",
    "gzip",
    "head",
    "id",
    "ln",
    "ls",
    "mkdir",
    "mktemp",
    "mv",
    "pwsh",
    "readlink",
    "rm",
    "rmdir",
    "sed",
    "sh",
    "sha256sum",
    "shasum",
    "sleep",
    "sort",
    "tail",
    "tar",
    "touch",
    "tr",
    "uname",
    "unzip",
    "wc",
    "wget",
];

/// The cache of pinned relkit builds below `home`, the case's home, as relkit and its
/// wrappers compute it from the case's environment: `%LOCALAPPDATA%\relkit\bin` on
/// Windows, `~/Library/Caches/relkit/bin` on macOS, `~/.cache/relkit/bin` elsewhere,
/// where `XDG_CACHE_HOME` is not set.
pub fn binary_cache(home: &Path) -> PathBuf {
    if cfg!(windows) {
        home.join("relkit").join("bin")
    } else if cfg!(target_os = "macos") {
        home.join("Library")
            .join("Caches")
            .join("relkit")
            .join("bin")
    } else {
        home.join(".cache").join("relkit").join("bin")
    }
}

/// A `PATH` with Git and the system's tools and no Python, for a case below `scratch`.
///
/// On Windows it holds Git for Windows' own directories (its `cmd`, the directory of
/// its `git.exe` and `usr/bin`, where `sh` and the POSIX tools are) and `System32`:
/// `py.exe` lives in the Windows directory itself and the Store's `python` aliases in
/// `WindowsApps`, so neither is on it. Elsewhere system directories hold Python too, so
/// it is one directory of the case's own with links to the tools a case needs.
pub fn python_free_path(scratch: &Path) -> Result<OsString, String> {
    let directories = if cfg!(windows) {
        windows_directories()?
    } else {
        vec![unix_directory(scratch)?]
    };
    std::env::join_paths(directories).map_err(|error| format!("cannot join a PATH: {error}"))
}

fn windows_directories() -> Result<Vec<PathBuf>, String> {
    let output = std::process::Command::new("git")
        .arg("--exec-path")
        .output()
        .map_err(|error| format!("cannot run git --exec-path: {error}"))?;
    let exec_path = PathBuf::from(String::from_utf8_lossy(&output.stdout).trim());
    // <root>/<mingw64, ucrt64, clangarm64...>/libexec/git-core
    let platform = exec_path
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| format!("unexpected Git exec path {}", exec_path.display()))?;
    let root = platform
        .parent()
        .ok_or_else(|| format!("unexpected Git exec path {}", exec_path.display()))?;
    let system_root = std::env::var_os("SYSTEMROOT")
        .map(PathBuf::from)
        .ok_or("SYSTEMROOT is not set")?;
    let directories: Vec<PathBuf> = [
        root.join("cmd"),
        platform.join("bin"),
        root.join("usr").join("bin"),
        system_root.join("System32"),
    ]
    .into_iter()
    .filter(|directory| directory.is_dir())
    .collect();
    if !directories
        .iter()
        .any(|directory| directory.join("sh.exe").is_file())
    {
        return Err(format!(
            "no sh.exe beside Git in {}: the Python-free PATH needs Git for Windows' shell",
            root.display()
        ));
    }
    Ok(directories)
}

fn unix_directory(scratch: &Path) -> Result<PathBuf, String> {
    let directory = scratch.join("path-without-python");
    std::fs::create_dir_all(&directory)
        .map_err(|error| format!("cannot create {}: {error}", directory.display()))?;
    let machine = std::env::var_os("PATH").unwrap_or_default();
    for tool in UNIX_TOOLS {
        if let Some(found) = find(tool, &machine) {
            #[cfg(unix)]
            std::os::unix::fs::symlink(&found, directory.join(tool)).map_err(|error| {
                format!(
                    "cannot link {} into {}: {error}",
                    found.display(),
                    directory.display()
                )
            })?;
            #[cfg(not(unix))]
            let _ = found;
        }
    }
    Ok(directory)
}

/// The executable `program` names on `path`, as a shell would find it.
pub fn find(program: &str, path: &OsStr) -> Option<PathBuf> {
    let suffixes: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd", ""]
    } else {
        &[""]
    };
    std::env::split_paths(path).find_map(|directory| {
        suffixes.iter().find_map(|suffix| {
            let candidate = directory.join(format!("{program}{suffix}"));
            candidate.is_file().then_some(candidate)
        })
    })
}

/// The shell that runs hooks on `path`: Git for Windows' `sh.exe`, or `/bin/sh`.
fn shell(path: &OsStr) -> Option<PathBuf> {
    if cfg!(windows) {
        find("sh", path)
    } else {
        Some(PathBuf::from("/bin/sh"))
    }
}

/// Refuse `environment` unless its `PATH` finds no Python, asked as a hook would ask:
/// `command -v` for each of `python`, `python3` and `py` in the shell, which prints each
/// name it finds. One name per `command -v`: dash, `/bin/sh` on Debian and Ubuntu,
/// reads only the first of several, so `command -v python python3 py` would ask there
/// about `python` alone.
pub fn assert_without_python(environment: &[(OsString, OsString)]) -> Result<(), String> {
    let path = environment
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("PATH"))
        .map(|(_, value)| value.clone())
        .unwrap_or_default();
    let shell = shell(&path).ok_or("no shell on the Python-free PATH")?;
    let script = format!(
        "for name in {}; do command -v \"$name\"; done; exit 0",
        PYTHON_NAMES.join(" ")
    );
    let directory = std::env::temp_dir();
    let output = process::run(
        &shell,
        &["-c", script.as_str()],
        &directory,
        environment,
        None,
    )?;
    if !output.stdout.trim().is_empty() {
        return Err(format!(
            "the Python-free PATH finds a Python: {}",
            output.stdout.trim()
        ));
    }
    Ok(())
}

/// The Python a hook of the reference would run with `environment`: the first of
/// [`PYTHON_NAMES`] on its `PATH` that runs `-c ""`, so a Store alias that only opens the
/// Store is passed over.
pub fn python(environment: &[(OsString, OsString)]) -> Result<PathBuf, String> {
    let path = environment
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("PATH"))
        .map(|(_, value)| value.clone())
        .unwrap_or_default();
    let directory = std::env::temp_dir();
    PYTHON_NAMES
        .iter()
        .filter_map(|name| find(name, &path))
        .find(|candidate| {
            process::run(candidate, &["-c", ""], &directory, environment, None)
                .is_ok_and(|output| output.code == 0)
        })
        .ok_or_else(|| {
            format!(
                "no working {} on the case's PATH, which a step that runs Python needs",
                PYTHON_NAMES.join(", ")
            )
        })
}

/// `environment` with its `PATH` replaced by `path`.
pub fn with_path(environment: &mut Vec<(OsString, OsString)>, path: OsString) {
    environment.retain(|(name, _)| !name.eq_ignore_ascii_case("PATH"));
    environment.push(("PATH".into(), path));
}
