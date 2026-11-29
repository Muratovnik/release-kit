//! The wrappers a tree on the pin layout runs relkit through, `.github/relkit` (POSIX
//! sh) and `.github/relkit.ps1` (PowerShell), as this relkit carries them, and what a
//! command that writes them into a tree needs besides their bytes.
//!
//! Both read the pin beside them and run the build it names from the binary cache
//! ([`crate::binary_cache`]), downloading and checking it on a miss; [`select`] is the
//! choice of build they make, for relkit to make the same one.
//!
//! A tree must hold the wrappers byte for byte as written here, whatever its checkout
//! does with line ends: sh stops at a carriage return. So `.gitattributes` gets
//! `text eol=lf` for both wrappers and the pin ([`with_attributes`], checked with
//! [`check_attributes`]), and the sh wrapper is indexed with mode 100755 ([`stage`]),
//! which on Windows with `core.fileMode=false` exists only in the index.

use std::ffi::OsString;
use std::io::Write;
use std::path::Path;

use crate::fault::Fault;
use crate::git;
use crate::pin::{self, Asset, Pin};
use crate::process::Cancel;
use crate::storage;

/// The sh wrapper's text.
pub const SH: &str = include_str!("wrappers/relkit.sh");
/// The PowerShell wrapper's text.
pub const PS1: &str = include_str!("wrappers/relkit.ps1");

/// One wrapper: where a tree keeps it and what it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wrapper {
    /// Relative to the tree's root, with `/`.
    pub path: &'static str,
    pub text: &'static str,
    /// Whether it is run as a program: indexed 100755, written with mode 0755.
    pub executable: bool,
}

pub const SH_WRAPPER: Wrapper = Wrapper {
    path: ".github/relkit",
    text: SH,
    executable: true,
};

pub const PS1_WRAPPER: Wrapper = Wrapper {
    path: ".github/relkit.ps1",
    text: PS1,
    executable: false,
};

/// Both wrappers, sh first.
pub const ALL: [Wrapper; 2] = [SH_WRAPPER, PS1_WRAPPER];

impl Wrapper {
    /// The mode Git indexes it with.
    pub fn mode(&self) -> &'static str {
        if self.executable { "100755" } else { "100644" }
    }

    /// Write it to `destination`, such as its place in a tree or the guard's copy,
    /// creating the directory. The bytes go to a new file beside it that then takes the
    /// name, so a shell reading the old script as it runs never reads a mixture; the
    /// mode is 0755 or 0644 where files have one.
    pub fn write(&self, destination: &Path) -> Result<(), Fault> {
        let failed =
            |error: std::io::Error| Fault::Failed(format!("{}: {error}", destination.display()));
        let directory = destination
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        std::fs::create_dir_all(directory).map_err(failed)?;
        let (staged, mut file) =
            storage::make_unique_file(directory, ".relkit-wrapper-", ".tmp").map_err(failed)?;
        let written = file
            .write_all(self.text.as_bytes())
            .and_then(|()| file.sync_all())
            .and_then(|()| {
                drop(file);
                set_mode(&staged, self.executable)
            })
            .and_then(|()| std::fs::rename(&staged, destination));
        if let Err(error) = written {
            let _ = std::fs::remove_file(&staged);
            return Err(failed(error));
        }
        Ok(())
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, executable: bool) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = if executable { 0o755 } else { 0o644 };
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _executable: bool) -> std::io::Result<()> {
    Ok(())
}

/// The attributes file the line ends are declared in, relative to the tree's root.
pub const GITATTRIBUTES: &str = ".gitattributes";

/// The lines that keep the wrappers and the pin LF in every checkout. Git applies the
/// last line that matches a path, so they go at the end of the file.
pub const ATTRIBUTE_LINES: [&str; 3] = [
    "/.github/relkit text eol=lf",
    "/.github/relkit.ps1 text eol=lf",
    "/.github/relkit.pin text eol=lf",
];

/// `.gitattributes` with [`ATTRIBUTE_LINES`] as its last lines, or `None` when `existing`
/// already ends with them. Earlier copies of the lines are dropped, since the last ones
/// decide; every other line stays as it was, and a file whose lines end with CRLF gets
/// the new ones with CRLF too. Applying it to its own result changes nothing.
pub fn with_attributes(existing: &str) -> Option<String> {
    let crlf = existing.contains("\r\n");
    let ours = |line: &str| ATTRIBUTE_LINES.contains(&line.trim_end_matches('\r'));
    let mut kept: Vec<&str> = existing.split_inclusive('\n').collect();
    // The tail already in place, perhaps followed by blank lines, is left alone.
    let significant: Vec<&str> = kept
        .iter()
        .map(|line| line.trim_end_matches(['\n', '\r']))
        .filter(|line| !line.trim().is_empty())
        .collect();
    if significant.ends_with(&ATTRIBUTE_LINES) && existing.ends_with('\n') {
        return None;
    }
    kept.retain(|line| !ours(line.trim_end_matches('\n')));
    let mut text: String = kept.concat();
    let end = if crlf { "\r\n" } else { "\n" };
    if !text.is_empty() && !text.ends_with('\n') {
        text.push_str(end);
    }
    for line in ATTRIBUTE_LINES {
        text.push_str(line);
        text.push_str(end);
    }
    Some(text)
}

/// The paths whose attributes [`check_attributes`] checks: both wrappers and the pin.
pub fn attributed_paths() -> [&'static str; 3] {
    [SH_WRAPPER.path, PS1_WRAPPER.path, pin::PIN_PATH]
}

/// Write both wrappers into the tree at `root` and end its `.gitattributes` with
/// [`ATTRIBUTE_LINES`]. Returns the paths it wrote, relative to `root`.
pub fn write_tree(root: &Path) -> Result<Vec<&'static str>, Fault> {
    let mut written = Vec::new();
    for wrapper in ALL {
        wrapper.write(&root.join(wrapper.path))?;
        written.push(wrapper.path);
    }
    let path = root.join(GITATTRIBUTES);
    let existing = match std::fs::read(&path) {
        Ok(bytes) => String::from_utf8(bytes)
            .map_err(|_| Fault::Failed(format!("{GITATTRIBUTES} is not UTF-8 text")))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(Fault::Failed(format!("{GITATTRIBUTES}: {error}"))),
    };
    if let Some(text) = with_attributes(&existing) {
        std::fs::write(&path, text)
            .map_err(|error| Fault::Failed(format!("{GITATTRIBUTES}: {error}")))?;
        written.push(GITATTRIBUTES);
    }
    Ok(written)
}

/// Index both wrappers and `.gitattributes` in the repository at `root`: the sh
/// wrapper with mode 100755 through `git add --chmod=+x`, whatever the file's own mode
/// or `core.fileMode` say.
pub fn stage(root: &Path, cancel: &Cancel) -> Result<(), Fault> {
    let executable: Vec<&str> = ALL
        .iter()
        .filter(|w| w.executable)
        .map(|w| w.path)
        .collect();
    let plain: Vec<&str> = ALL
        .iter()
        .filter(|w| !w.executable)
        .map(|w| w.path)
        .chain([GITATTRIBUTES])
        .collect();
    for (flags, paths) in [
        (&["add", "--chmod=+x", "--"][..], executable),
        (&["add", "--"][..], plain),
    ] {
        let arguments: Vec<&str> = flags.iter().copied().chain(paths).collect();
        let output = git::run(root, &arguments, None, cancel)?;
        if !output.success() {
            return Err(Fault::Failed(format!(
                "git {} failed: {}",
                arguments.join(" "),
                output.message("no message")
            )));
        }
    }
    Ok(())
}

/// Refuse unless Git, asked with `git check-attr text eol`, applies `text` and `eol=lf`
/// to both wrappers and the pin in the repository at `root`: another attributes file or
/// a later line may still override the lines [`with_attributes`] wrote.
pub fn check_attributes(root: &Path, cancel: &Cancel) -> Result<(), Fault> {
    let paths = attributed_paths();
    let arguments: Vec<&str> = ["check-attr", "text", "eol", "--"]
        .into_iter()
        .chain(paths)
        .collect();
    let output = git::run(root, &arguments, None, cancel)?;
    if !output.success() {
        return Err(Fault::Failed(format!(
            "git check-attr failed: {}",
            output.message("no message")
        )));
    }
    let problems = attribute_problems(&String::from_utf8_lossy(&output.stdout), &paths);
    if problems.is_empty() {
        Ok(())
    } else {
        Err(Fault::Failed(format!(
            "{GITATTRIBUTES} does not keep the wrappers and the pin LF: {}",
            problems.join("; ")
        )))
    }
}

/// What `git check-attr text eol` printed that is not `text: set` and `eol: lf` for each
/// of `paths`, one phrase each.
pub fn attribute_problems(output: &str, paths: &[&str]) -> Vec<String> {
    let mut problems = Vec::new();
    for path in paths {
        for (attribute, wanted) in [("text", "set"), ("eol", "lf")] {
            let prefix = format!("{path}: {attribute}: ");
            let value = output
                .lines()
                .find_map(|line| line.strip_prefix(prefix.as_str()));
            match value {
                Some(value) if value == wanted => {}
                Some(value) => problems.push(format!("{path} has {attribute} {value}")),
                None => problems.push(format!("Git did not report {attribute} for {path}")),
            }
        }
    }
    problems
}

/// The facts the choice of a build depends on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Host {
    pub system: System,
    pub arm64: bool,
    /// Linux with musl's loader in `/lib`.
    pub musl: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    Linux,
    MacOs,
    Windows,
}

impl Host {
    /// This system as the wrappers see it: on Windows ARM64 when
    /// `PROCESSOR_ARCHITECTURE` or `PROCESSOR_ARCHITEW6432` says so, on Linux musl when
    /// `/lib` holds a `ld-musl-*` loader.
    pub fn current() -> Host {
        let system = if cfg!(windows) {
            System::Windows
        } else if cfg!(target_os = "macos") {
            System::MacOs
        } else {
            System::Linux
        };
        let arm64 = match system {
            System::Windows => {
                cfg!(target_arch = "aarch64")
                    || ["PROCESSOR_ARCHITECTURE", "PROCESSOR_ARCHITEW6432"]
                        .iter()
                        .any(|name| std::env::var_os(name) == Some(OsString::from("ARM64")))
            }
            System::Linux | System::MacOs => cfg!(target_arch = "aarch64"),
        };
        let musl = system == System::Linux
            && std::fs::read_dir("/lib").is_ok_and(|entries| {
                entries
                    .flatten()
                    .any(|entry| entry.file_name().to_string_lossy().starts_with("ld-musl-"))
            });
        Host {
            system,
            arm64,
            musl,
        }
    }

    /// The target whose build this host runs, and on Windows on ARM the x64 target it
    /// runs under emulation when the pin names no ARM build.
    pub fn targets(&self) -> (String, Option<&'static str>) {
        let architecture = if self.arm64 { "aarch64" } else { "x86_64" };
        match self.system {
            System::Windows if self.arm64 => (
                "aarch64-pc-windows-msvc".to_owned(),
                Some("x86_64-pc-windows-msvc"),
            ),
            System::Windows => ("x86_64-pc-windows-msvc".to_owned(), None),
            System::MacOs => (format!("{architecture}-apple-darwin"), None),
            System::Linux => {
                let libc = if self.musl { "musl" } else { "gnu" };
                (format!("{architecture}-unknown-linux-{libc}"), None)
            }
        }
    }
}

/// Every target the wrappers and [`Host::targets`] choose between: the builds a pin can
/// name. A release's `sha256.sum` may list other `relkit-*` files, which are not these.
pub const TARGETS: [&str; 8] = [
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
    "x86_64-unknown-linux-musl",
    "aarch64-unknown-linux-musl",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
    "x86_64-pc-windows-msvc",
    "aarch64-pc-windows-msvc",
];

/// The archive `pin` names for `host`, as the wrappers choose it, or the refusal they
/// give: `no build for <target> is pinned`.
pub fn select<'p>(pin: &'p Pin, host: &Host) -> Result<&'p Asset, String> {
    let (target, fallback) = host.targets();
    pin.asset(&target)
        .or_else(|| fallback.and_then(|fallback| pin.asset(fallback)))
        .ok_or_else(|| format!("no build for {target} is pinned in {}", pin::PIN_PATH))
}

#[cfg(test)]
mod tests;
