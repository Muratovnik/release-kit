//! The release candidate smoke behind `relkit-candidate-smoke ASSETS VERSION`: the
//! files a release would publish, checked as a user receives them, on the machine the
//! smoke runs on and without Python.
//!
//! Seven steps, each printing one line `<step>: pass` or `<step>: FAIL <reason>`; the
//! first failure ends the run:
//!
//! 1. `assets`: ASSETS holds exactly the release's eight files: one archive for each
//!    target of `dist-workspace.toml`, `sha256.sum` and the two installers.
//! 2. `sums`: each archive's SHA-256 is its line of `sha256.sum`, and that file names
//!    no other `relkit-*` file.
//! 3. `layout`: each archive holds the executable where the release's layout puts it,
//!    and beside it the license files every copy must carry ([`LICENSE_FILES`]).
//! 4. `unpacked`: the executable from this host's archive reports VERSION.
//! 5. `installer`: this host's installer installs from a local server over ASSETS into
//!    a scratch directory, and the installed relkit reports VERSION.
//! 6. `wrapper`: in a scratch repository pinned to the candidate, this host's wrapper
//!    fetches the build from that server and runs it, which reports VERSION.
//! 7. `audit`: the installed relkit's audit, with the real engines, finds a synthetic
//!    credential in a repository without a pin and passes once it is removed.
//!
//! Before the first child starts, a `path` line says whether the children's `PATH`
//! finds no Python. Every program the smoke starts is resolved to an absolute path
//! first. On Windows the children's `PATH` drops every directory that holds `python`,
//! `python3` or `py` (with any `PATHEXT`) and the Store's `WindowsApps`; elsewhere the
//! system directories that hold Python also hold Git, `tar` and `sh`, so a directory of
//! stubs goes first instead, each of which prints [`MARKER`] and exits 127, and a child
//! whose output carries the marker fails its step.
//!
//! The release's layout is stated here, apart from relkit's own reading of it, so the
//! smoke is an independent oracle: `relkit-<target>.tar.gz` holds `relkit-<target>/relkit`,
//! `relkit-<target>.zip` holds `relkit.exe` at its root, each with its license files
//! beside it.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::fixture::Scratch;
use crate::isolation::{self, PYTHON_NAMES};
use crate::mirror::Mirror;
use crate::pack::{self, Packed};
use crate::pin_layout;
use crate::process::{self, Output};
use crate::sha256;

/// The dist configuration the release is built from, whose targets name the archives.
pub const DIST_WORKSPACE: &str = include_str!("../../../dist-workspace.toml");

/// The checksum file and the two installers the release publishes beside its archives.
pub const SUMS: &str = "sha256.sum";
pub const SH_INSTALLER: &str = "relkit-installer.sh";
pub const PS1_INSTALLER: &str = "relkit-installer.ps1";
/// The manifest `relkit release bundle` writes beside the files of a CI candidate.
/// `relkit release prepare --ci-run` downloads that artifact and smokes the directory
/// with the manifest in it; it is no release file.
pub const CANDIDATE_MANIFEST: &str = "relkit-candidate.json";

/// What a Python stub prints: a child's output that carries it started Python.
pub const MARKER: &str = "relkit-candidate-smoke: a child started Python";

/// The starter policy a new adopter copies, for the onboarding audit.
const ONBOARDING: [(&str, &[u8]); 3] = [
    (
        "relkit.toml",
        include_bytes!("../../../examples/audit/relkit.toml"),
    ),
    (
        ".betterleaks.toml",
        include_bytes!("../../../examples/audit/.betterleaks.toml"),
    ),
    (
        ".gitignore",
        include_bytes!("../../../examples/audit/.gitignore"),
    ),
];

/// How long a child may run; the audit may first download its engines.
const CHILD_DEADLINE: Duration = Duration::from_secs(300);
const AUDIT_DEADLINE: Duration = Duration::from_secs(900);

// The release's layout.

fn is_windows_target(target: &str) -> bool {
    target.contains("-windows-")
}

/// The archive the release publishes for `target`.
pub fn archive_name(target: &str) -> String {
    if is_windows_target(target) {
        format!("relkit-{target}.zip")
    } else {
        format!("relkit-{target}.tar.gz")
    }
}

/// The executable's file name for `target`.
pub fn executable_file(target: &str) -> &'static str {
    if is_windows_target(target) {
        "relkit.exe"
    } else {
        "relkit"
    }
}

/// The license files each archive carries beside the executable: release-kit's own
/// license, and the notices of the crates linked into the executable, whose licenses
/// require their text to travel with every copy.
pub const LICENSE_FILES: [&str; 2] = ["LICENSE", "THIRD-PARTY-LICENSES.md"];

/// Where `file`, shipped beside the executable, sits inside the archive for `target`.
pub fn beside_executable(target: &str, file: &str) -> String {
    if is_windows_target(target) {
        file.to_owned()
    } else {
        format!("relkit-{target}/{file}")
    }
}

/// Where the executable sits inside the archive for `target`.
pub fn executable_member(target: &str) -> String {
    beside_executable(target, executable_file(target))
}

/// The targets `[dist] targets` of a dist configuration names.
pub fn dist_targets(text: &str) -> Result<Vec<String>, String> {
    let table: toml::Table =
        toml::from_str(text).map_err(|error| format!("dist-workspace.toml: {error}"))?;
    let targets = table
        .get("dist")
        .and_then(|dist| dist.get("targets"))
        .and_then(toml::Value::as_array)
        .ok_or("dist-workspace.toml has no [dist] targets")?;
    targets
        .iter()
        .map(|target| {
            target
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("dist-workspace.toml: target {target} is not a string"))
        })
        .collect()
}

/// The target whose archive this host runs: on Windows arm64, which has no build of
/// its own, the x64 one under emulation.
pub fn host_archive_target() -> String {
    match pack::host_target().as_str() {
        "aarch64-pc-windows-msvc" => "x86_64-pc-windows-msvc".to_owned(),
        host => host.to_owned(),
    }
}

// Step 1: the set of assets.

/// The eight files of a release of `targets`.
pub fn expected_assets(targets: &[String]) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = targets.iter().map(|target| archive_name(target)).collect();
    for name in [SUMS, SH_INSTALLER, PS1_INSTALLER] {
        names.insert(name.to_owned());
    }
    names
}

/// Refuse unless `present` is exactly the release's files for `targets`, beside at most
/// the [`CANDIDATE_MANIFEST`] of a CI candidate.
pub fn check_assets(present: &BTreeSet<String>, targets: &[String]) -> Result<(), String> {
    let expected = expected_assets(targets);
    let missing: Vec<&str> = expected.difference(present).map(String::as_str).collect();
    let extra: Vec<&str> = present
        .difference(&expected)
        .map(String::as_str)
        .filter(|name| *name != CANDIDATE_MANIFEST)
        .collect();
    let mut problems = Vec::new();
    if !missing.is_empty() {
        problems.push(format!("missing {}", missing.join(", ")));
    }
    if !extra.is_empty() {
        problems.push(format!("not a release file: {}", extra.join(", ")));
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

// Step 2: the checksums.

/// The lines of `sha256.sum` in the form dist writes it: `<hex> *<file>` each, then an
/// empty last line; a file name to its digest.
pub fn read_sums(text: &str) -> Result<BTreeMap<String, String>, String> {
    let mut sums = BTreeMap::new();
    let mut ended = false;
    for (index, line) in text.split('\n').enumerate() {
        let number = index + 1;
        if line.is_empty() {
            ended = true;
            continue;
        }
        if ended {
            return Err(format!("{SUMS} line {number} follows an empty line"));
        }
        let (digest, file) = line
            .split_once(" *")
            .ok_or_else(|| format!("{SUMS} line {number} is not `<sha256> *<file>`"))?;
        let hexadecimal = digest.len() == 64
            && digest
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        if !hexadecimal {
            return Err(format!(
                "{SUMS} line {number} does not start with a lowercase SHA-256"
            ));
        }
        if file.is_empty() || file.contains(['/', '\\']) || file.trim() != file {
            return Err(format!(
                "{SUMS} line {number} names no plain file: {file:?}"
            ));
        }
        if sums.insert(file.to_owned(), digest.to_owned()).is_some() {
            return Err(format!("{SUMS} names {file} twice"));
        }
    }
    Ok(sums)
}

/// Refuse unless each archive's digest in `archives` is its line in `sums`, and `sums`
/// has a `relkit-*` line for no other file.
pub fn check_sums(
    sums: &BTreeMap<String, String>,
    archives: &BTreeMap<String, String>,
) -> Result<(), String> {
    let mut problems = Vec::new();
    for (file, digest) in archives {
        match sums.get(file) {
            None => problems.push(format!("{SUMS} has no line for {file}")),
            Some(listed) if listed != digest => {
                problems.push(format!("{file} has SHA-256 {digest}, {SUMS} says {listed}"));
            }
            Some(_) => {}
        }
    }
    for file in sums.keys() {
        if file.starts_with("relkit-") && !archives.contains_key(file) {
            problems.push(format!(
                "{SUMS} has a line for {file}, which is not an archive of the release"
            ));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

// Step 3: the layout.

/// What kind of entry an archive member is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Directory,
    Other,
}

/// One member of an archive, by the name the archive gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub name: String,
    pub kind: Kind,
}

/// Refuse unless the archive of `target` holding `members` follows the release's
/// layout: the executable and the [`LICENSE_FILES`] as regular files at their places,
/// every member of a tar.gz inside its directory, every member of a ZIP at its root,
/// and no other member with the executable's name.
pub fn check_layout(target: &str, members: &[Member]) -> Result<(), String> {
    let archive = archive_name(target);
    let executable = executable_member(target);
    match members.iter().find(|member| member.name == executable) {
        None => return Err(format!("{archive} has no {executable}")),
        Some(member) if member.kind != Kind::File => {
            return Err(format!("{archive}: {executable} is not a regular file"));
        }
        Some(_) => {}
    }
    let missing: Vec<String> = LICENSE_FILES
        .iter()
        .map(|file| beside_executable(target, file))
        .filter(|place| {
            !members
                .iter()
                .any(|member| member.name == *place && member.kind == Kind::File)
        })
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "{archive} has no {} as a regular file",
            missing.join(", ")
        ));
    }
    let directory = format!("relkit-{target}");
    let placed = |member: &Member| {
        let name = member.name.replace('\\', "/");
        let trimmed = name.trim_end_matches('/');
        let escapes = name.starts_with('/') || name.split('/').any(|part| part == "..");
        let base = trimmed.rsplit('/').next().unwrap_or(trimmed);
        let inside = if is_windows_target(target) {
            !trimmed.contains('/') && member.kind != Kind::Directory
        } else {
            trimmed == directory || trimmed.starts_with(&format!("{directory}/"))
        };
        let another_executable = member.name != executable && base == executable_file(target);
        inside && !escapes && !another_executable
    };
    let misplaced: Vec<&str> = members
        .iter()
        .filter(|member| !placed(member))
        .map(|member| member.name.as_str())
        .collect();
    if misplaced.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{archive} has members outside the release's layout: {}",
            misplaced.join(", ")
        ))
    }
}

/// The members of the archive of `target` at `path`, and the executable's bytes.
fn read_archive(target: &str, path: &Path) -> Result<(Vec<Member>, Option<Vec<u8>>), String> {
    let file = std::fs::File::open(path)
        .map_err(|error| format!("cannot open {}: {error}", path.display()))?;
    let executable = executable_member(target);
    let unreadable =
        |error: &dyn std::fmt::Display| format!("cannot read {}: {error}", path.display());
    let mut members = Vec::new();
    let mut bytes = None;
    if is_windows_target(target) {
        let mut archive = zip::ZipArchive::new(file).map_err(|error| unreadable(&error))?;
        for index in 0..archive.len() {
            let mut entry = archive
                .by_index(index)
                .map_err(|error| unreadable(&error))?;
            let kind = if entry.is_dir() {
                Kind::Directory
            } else if entry.is_file() {
                Kind::File
            } else {
                Kind::Other
            };
            let name = entry
                .name()
                .map_err(|error| unreadable(&error))?
                .into_owned();
            if name == executable && kind == Kind::File {
                let mut content = Vec::new();
                entry
                    .read_to_end(&mut content)
                    .map_err(|error| unreadable(&error))?;
                bytes = Some(content);
            }
            members.push(Member { name, kind });
        }
    } else {
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(file));
        for entry in archive.entries().map_err(|error| unreadable(&error))? {
            let mut entry = entry.map_err(|error| unreadable(&error))?;
            let entry_type = entry.header().entry_type();
            let kind = if entry_type.is_dir() {
                Kind::Directory
            } else if entry_type.is_file() {
                Kind::File
            } else {
                Kind::Other
            };
            let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
            if name == executable && kind == Kind::File {
                let mut content = Vec::new();
                entry
                    .read_to_end(&mut content)
                    .map_err(|error| unreadable(&error))?;
                bytes = Some(content);
            }
            members.push(Member { name, kind });
        }
    }
    Ok((members, bytes))
}

// The children's PATH.

/// The extensions a Windows shell tries, from `PATHEXT`, in its order.
pub fn extensions(pathext: Option<&OsStr>) -> Vec<String> {
    let value = pathext
        .map(|value| value.to_string_lossy().into_owned())
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".to_owned());
    value
        .split(';')
        .map(str::trim)
        .filter(|extension| !extension.is_empty())
        .map(str::to_owned)
        .collect()
}

/// How a shell finds programs: on Windows a name with each extension of `PATHEXT`, then
/// as written (Git Bash runs an extensionless script); elsewhere as written, if
/// executable.
#[derive(Debug, Clone)]
pub struct Lookup {
    pub windows: bool,
    pub extensions: Vec<String>,
}

impl Lookup {
    /// The lookup of this host, with this process's `PATHEXT`.
    pub fn host() -> Lookup {
        Lookup {
            windows: cfg!(windows),
            extensions: extensions(std::env::var_os("PATHEXT").as_deref()),
        }
    }

    fn candidates(&self, name: &str) -> Vec<String> {
        let mut names = Vec::new();
        if self.windows {
            names.extend(
                self.extensions
                    .iter()
                    .map(|extension| format!("{name}{extension}")),
            );
        }
        names.push(name.to_owned());
        names
    }

    fn runnable(&self, path: &Path) -> bool {
        path.is_file() && (self.windows || executable_mode(path))
    }

    /// The program `name` runs on `path`, as a shell would find it.
    pub fn find(&self, name: &str, path: &[PathBuf]) -> Option<PathBuf> {
        path.iter()
            .filter(|directory| !directory.as_os_str().is_empty())
            .find_map(|directory| {
                self.candidates(name)
                    .into_iter()
                    .map(|candidate| directory.join(candidate))
                    .find(|candidate| self.runnable(candidate))
            })
    }

    /// Whether `directory` holds a program any of [`PYTHON_NAMES`] would run.
    fn holds_python(&self, directory: &Path) -> bool {
        PYTHON_NAMES
            .iter()
            .any(|name| self.find(name, &[directory.to_path_buf()]).is_some())
    }
}

/// Whether a file's mode lets someone run it, where files have one.
fn executable_mode(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|metadata| metadata.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        true
    }
}

/// Whether `directory` is, or lies below, a `WindowsApps` directory, where the Store's
/// `python` aliases are.
fn is_windows_apps(directory: &Path) -> bool {
    directory
        .components()
        .any(|part| part.as_os_str().eq_ignore_ascii_case("WindowsApps"))
}

/// `path` without the directories that hold a Python by `lookup`, without `WindowsApps`
/// and without empty entries.
pub fn without_python(path: &[PathBuf], lookup: &Lookup) -> Vec<PathBuf> {
    path.iter()
        .filter(|directory| !directory.as_os_str().is_empty())
        .filter(|directory| !is_windows_apps(directory) && !lookup.holds_python(directory))
        .cloned()
        .collect()
}

/// Refuse unless each of [`PYTHON_NAMES`] finds nothing on `path`, or a stub in `stubs`.
pub fn check_no_python(
    path: &[PathBuf],
    lookup: &Lookup,
    stubs: Option<&Path>,
) -> Result<(), String> {
    let found: Vec<String> = PYTHON_NAMES
        .iter()
        .filter_map(|name| lookup.find(name, path).map(|found| (name, found)))
        .filter(|(_, found)| stubs.is_none_or(|stubs| found.parent() != Some(stubs)))
        .map(|(name, found)| format!("{name} is {}", found.display()))
        .collect();
    if found.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "the children's PATH finds a Python: {}",
            found.join(", ")
        ))
    }
}

/// Write a stub for each of [`PYTHON_NAMES`] into `directory`: it prints [`MARKER`] and
/// exits 127, as a missing command does.
fn write_stubs(directory: &Path) -> Result<(), String> {
    std::fs::create_dir_all(directory)
        .map_err(|error| format!("cannot create {}: {error}", directory.display()))?;
    for name in PYTHON_NAMES {
        let path = directory.join(name);
        std::fs::write(&path, format!("#!/bin/sh\necho '{MARKER}' >&2\nexit 127\n"))
            .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
        make_executable(&path)?;
    }
    Ok(())
}

fn make_executable(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .map_err(|error| format!("cannot make {} executable: {error}", path.display()))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Whether `output` names `version` as one of its words.
pub fn names_version(output: &str, version: &str) -> bool {
    output.split_whitespace().any(|word| word == version)
}

// The run.

/// Print the line of `step` and hand its value on, or nothing once it failed.
fn report<T>(step: &str, outcome: Result<(T, String), String>) -> Option<T> {
    match outcome {
        Ok((value, detail)) if detail.is_empty() => {
            println!("{step}: pass");
            Some(value)
        }
        Ok((value, detail)) => {
            println!("{step}: pass ({detail})");
            Some(value)
        }
        Err(reason) => {
            println!("{step}: FAIL {}", reason.replace('\n', " | "));
            None
        }
    }
}

/// What the steps after the archive checks share.
struct World {
    scratch: Scratch,
    assets: PathBuf,
    version: String,
    target: String,
    /// The archives as a pin names them, in the order of the targets.
    packed: Vec<Packed>,
    git: PathBuf,
    /// The shell that runs this host's installer and wrapper: `powershell` on Windows,
    /// `sh` elsewhere.
    shell: PathBuf,
    path: OsString,
    stubs: Option<PathBuf>,
}

/// The smoke over the release files in `assets`; true when every step passed.
pub fn smoke(assets: &Path, version: &str) -> bool {
    run(assets, version).is_some()
}

fn run(assets: &Path, version: &str) -> Option<()> {
    let targets = report("assets", assets_step(assets))?;
    let packed = report("sums", sums_step(assets, &targets))?;
    let target = host_archive_target();
    let executable = report("layout", layout_step(assets, &targets, &target))?;
    let world = report("path", path_step(assets, version, &target, packed))?;
    report("unpacked", world.unpacked(&executable))?;
    let mirror = match Mirror::serve(&world.assets) {
        Ok(mirror) => mirror,
        Err(error) => {
            println!("installer: FAIL cannot start the local server: {error}");
            return None;
        }
    };
    let installed = report("installer", world.installer(&mirror))?;
    report("wrapper", world.wrapper(&mirror))?;
    drop(mirror);
    report("audit", world.audit(&installed))?;
    Some(())
}

fn assets_step(assets: &Path) -> Result<(Vec<String>, String), String> {
    let targets = dist_targets(DIST_WORKSPACE)?;
    let entries = std::fs::read_dir(assets)
        .map_err(|error| format!("cannot read {}: {error}", assets.display()))?;
    let mut present = BTreeSet::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("cannot read {}: {error}", assets.display()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_file = entry.file_type().is_ok_and(|kind| kind.is_file());
        present.insert(if is_file { name } else { format!("{name}/") });
    }
    check_assets(&present, &targets)?;
    Ok((targets, String::new()))
}

fn sums_step(assets: &Path, targets: &[String]) -> Result<(Vec<Packed>, String), String> {
    let path = assets.join(SUMS);
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let sums = read_sums(&text)?;
    let mut digests = BTreeMap::new();
    let mut packed = Vec::new();
    for target in targets {
        let file = archive_name(target);
        let path = assets.join(&file);
        let bytes = std::fs::read(&path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        let digest = sha256::hex_digest(&bytes);
        digests.insert(file.clone(), digest.clone());
        packed.push(Packed {
            target: target.clone(),
            file,
            size: bytes.len() as u64,
            sha256: digest,
        });
    }
    check_sums(&sums, &digests)?;
    Ok((packed, String::new()))
}

fn layout_step(assets: &Path, targets: &[String], host: &str) -> Result<(Vec<u8>, String), String> {
    if !targets.iter().any(|target| target == host) {
        return Err(format!("the release has no archive for this host, {host}"));
    }
    let mut problems = Vec::new();
    let mut executable = None;
    for target in targets {
        let (members, bytes) = read_archive(target, &assets.join(archive_name(target)))?;
        if let Err(problem) = check_layout(target, &members) {
            problems.push(problem);
        }
        if target == host {
            executable = bytes;
        }
    }
    if !problems.is_empty() {
        return Err(problems.join("; "));
    }
    let executable =
        executable.ok_or_else(|| format!("{} holds no executable", archive_name(host)))?;
    Ok((executable, String::new()))
}

/// Resolve the programs the smoke starts on this process's `PATH`, then build the
/// children's and check that it finds no Python.
fn path_step(
    assets: &Path,
    version: &str,
    target: &str,
    packed: Vec<Packed>,
) -> Result<(World, String), String> {
    let lookup = Lookup::host();
    let inherited: Vec<PathBuf> =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    let git = lookup.find("git", &inherited).ok_or("no git on PATH")?;
    let shell_name = if cfg!(windows) { "powershell" } else { "sh" };
    let shell = lookup
        .find(shell_name, &inherited)
        .ok_or_else(|| format!("no {shell_name} on PATH"))?;
    let scratch = Scratch::new()?;
    let (children, stubs) = if cfg!(windows) {
        (without_python(&inherited, &lookup), None)
    } else {
        let stubs = scratch.base.join("python-stubs");
        write_stubs(&stubs)?;
        let mut children = vec![stubs.clone()];
        children.extend(inherited.iter().cloned());
        (children, Some(stubs))
    };
    check_no_python(&children, &lookup, stubs.as_deref())?;
    let path =
        std::env::join_paths(&children).map_err(|error| format!("cannot join a PATH: {error}"))?;
    let world = World {
        scratch,
        assets: dunce::canonicalize(assets)
            .map_err(|error| format!("cannot resolve {}: {error}", assets.display()))?,
        version: version.to_owned(),
        target: target.to_owned(),
        packed,
        git,
        shell,
        path,
        stubs,
    };
    // Ask the shell too, as a child's own lookup would.
    let output = if cfg!(windows) {
        world.child(
            &world.shell.clone(),
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Get-Command -CommandType Application -Name python,python3,py -ErrorAction SilentlyContinue | ForEach-Object { $_.Source }",
            ],
            &world.scratch.base,
            CHILD_DEADLINE,
        )?
    } else {
        world.child(
            &world.shell.clone(),
            &[
                "-c",
                "for name in python python3 py; do command -v \"$name\"; done; exit 0",
            ],
            &world.scratch.base,
            CHILD_DEADLINE,
        )?
    };
    let found: Vec<&str> = output
        .stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter(|line| {
            world
                .stubs
                .as_ref()
                .is_none_or(|stubs| Path::new(line).parent() != Some(stubs.as_path()))
        })
        .collect();
    if !found.is_empty() {
        return Err(format!(
            "the children's shell finds a Python: {}",
            found.join(", ")
        ));
    }
    let detail = format!(
        "git {}, shell {}",
        world.git.display(),
        world.shell.display()
    );
    Ok((world, detail))
}

impl World {
    /// The environment every child starts from: the scratch environment (its own home,
    /// Git configuration and temporary directory), the children's `PATH`, no `RELKIT_*`
    /// variable but the engine cache the smoke inherited, and Git kept from looking for
    /// a repository above the scratch directory.
    fn environment(&self) -> Vec<(OsString, OsString)> {
        let mut environment: Vec<(OsString, OsString)> = self
            .scratch
            .environment()
            .iter()
            .filter(|(name, _)| {
                !name
                    .to_string_lossy()
                    .to_ascii_uppercase()
                    .starts_with("RELKIT_")
            })
            .cloned()
            .collect();
        isolation::with_path(&mut environment, self.path.clone());
        environment.push((
            "GIT_CEILING_DIRECTORIES".into(),
            self.scratch.base.clone().into(),
        ));
        for name in ["RELKIT_CACHE_DIR", "RELKIT_APPROVED_EXTERNAL_CACHE"] {
            if let Some(value) = std::env::var_os(name) {
                environment.push((name.into(), value));
            }
        }
        if !cfg!(windows) {
            environment.push((
                "XDG_CACHE_HOME".into(),
                self.scratch.base.join("cache").into(),
            ));
        }
        environment
    }

    /// Run `program` in `directory` with the children's environment and `extra`, and
    /// refuse output that carries [`MARKER`].
    fn child_with<S: AsRef<OsStr>>(
        &self,
        program: &Path,
        arguments: &[S],
        directory: &Path,
        extra: &[(&str, OsString)],
        deadline: Duration,
    ) -> Result<Output, String> {
        let mut environment = self.environment();
        for (name, value) in extra {
            environment.retain(|(existing, _)| !existing.eq_ignore_ascii_case(name));
            environment.push(((*name).into(), value.clone()));
        }
        let output =
            process::run_until(program, arguments, directory, &environment, None, deadline)?;
        if output.stdout.contains(MARKER) || output.stderr.contains(MARKER) {
            return Err(format!("{} started Python", program.display()));
        }
        Ok(output)
    }

    fn child<S: AsRef<OsStr>>(
        &self,
        program: &Path,
        arguments: &[S],
        directory: &Path,
        deadline: Duration,
    ) -> Result<Output, String> {
        self.child_with(program, arguments, directory, &[], deadline)
    }

    fn directory(&self, name: &str) -> Result<PathBuf, String> {
        let directory = self.scratch.base.join(name);
        std::fs::create_dir_all(&directory)
            .map_err(|error| format!("cannot create {}: {error}", directory.display()))?;
        Ok(directory)
    }

    /// Refuse unless `relkit --version`, run in `directory`, names the version.
    fn check_version(
        &self,
        relkit: &Path,
        directory: &Path,
        extra: &[(&str, OsString)],
    ) -> Result<String, String> {
        let output = self.child_with(relkit, &["--version"], directory, extra, CHILD_DEADLINE)?;
        let first = output
            .stdout
            .lines()
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned();
        if output.code != 0 {
            return Err(format!(
                "{} --version exited {}: {}",
                relkit.display(),
                output.code,
                output.stderr.trim()
            ));
        }
        if !names_version(&output.stdout, &self.version) {
            return Err(format!(
                "{} --version does not name {}: {first:?}",
                relkit.display(),
                self.version
            ));
        }
        Ok(first)
    }

    fn powershell_file(&self, script: &Path) -> Vec<OsString> {
        [
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ]
        .into_iter()
        .map(OsString::from)
        .chain(std::iter::once(script.as_os_str().to_owned()))
        .collect()
    }

    fn served(&self, mirror: &Mirror) -> usize {
        let file = archive_name(&self.target);
        mirror
            .requests()
            .iter()
            .filter(|request| {
                request.file == file && request.method == "GET" && request.status == 200
            })
            .count()
    }

    fn unpacked(&self, executable: &[u8]) -> Result<((), String), String> {
        let directory = self.directory("unpacked")?;
        let path = directory.join(executable_file(&self.target));
        std::fs::write(&path, executable)
            .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
        make_executable(&path)?;
        let first = self.check_version(&path, &self.directory("work")?, &[])?;
        Ok(((), format!("{}: {first}", archive_name(&self.target))))
    }

    fn installer(&self, mirror: &Mirror) -> Result<(PathBuf, String), String> {
        let install = self.directory("install")?;
        let extra = [
            ("RELKIT_DOWNLOAD_URL", OsString::from(mirror.url())),
            ("RELKIT_UNMANAGED_INSTALL", install.clone().into_os_string()),
            ("RELKIT_NO_MODIFY_PATH", OsString::from("1")),
        ];
        let (script, arguments) = if cfg!(windows) {
            let script = self.assets.join(PS1_INSTALLER);
            let arguments = self.powershell_file(&script);
            (script, arguments)
        } else {
            let script = self.assets.join(SH_INSTALLER);
            (script.clone(), vec![script.into_os_string()])
        };
        let work = self.directory("work")?;
        let output = self.child_with(&self.shell, &arguments, &work, &extra, CHILD_DEADLINE)?;
        if output.code != 0 {
            return Err(format!(
                "{} exited {}: {} {}",
                script.display(),
                output.code,
                output.stdout.trim(),
                output.stderr.trim()
            ));
        }
        if self.served(mirror) == 0 {
            return Err(format!(
                "the installer did not fetch {} from the local server",
                archive_name(&self.target)
            ));
        }
        let installed = install.join(executable_file(&self.target));
        if !installed.is_file() {
            return Err(format!("the installer left no {}", installed.display()));
        }
        let first = self.check_version(&installed, &work, &[])?;
        Ok((
            installed,
            format!("{} {}: {first}", self.shell.display(), script.display()),
        ))
    }

    fn wrapper(&self, mirror: &Mirror) -> Result<((), String), String> {
        let root = self.directory("pinned")?;
        let init = self.child(
            &self.git,
            &["init", "-q", "--template="],
            &root,
            CHILD_DEADLINE,
        )?;
        if init.code != 0 {
            return Err(format!("git init failed: {}", init.stderr.trim()));
        }
        let pin = pin_layout::pin_text_for(&self.version, &self.packed);
        let files: [(&str, &[u8]); 3] = [
            (pin_layout::PIN, pin.as_bytes()),
            (pin_layout::SH_WRAPPER, pin_layout::SH_WRAPPER_BYTES),
            (pin_layout::PS1_WRAPPER, pin_layout::PS1_WRAPPER_BYTES),
        ];
        for (relative, bytes) in files {
            let path = root.join(relative);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
            }
            std::fs::write(&path, bytes)
                .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
        }
        make_executable(&root.join(pin_layout::SH_WRAPPER))?;
        let before = self.served(mirror);
        let wrapper = if cfg!(windows) {
            pin_layout::PS1_WRAPPER
        } else {
            pin_layout::SH_WRAPPER
        };
        let mut arguments = if cfg!(windows) {
            self.powershell_file(Path::new(wrapper))
        } else {
            vec![OsString::from(wrapper)]
        };
        arguments.push("--version".into());
        let extra = [("RELKIT_DOWNLOAD_URL", OsString::from(mirror.url()))];
        let output = self.child_with(&self.shell, &arguments, &root, &extra, CHILD_DEADLINE)?;
        if output.code != 0 {
            return Err(format!(
                "{wrapper} --version exited {}: {}",
                output.code,
                output.stderr.trim()
            ));
        }
        if !names_version(&output.stdout, &self.version) {
            return Err(format!(
                "{wrapper} --version does not name {}: {:?}",
                self.version,
                output.stdout.trim()
            ));
        }
        if self.served(mirror) <= before {
            return Err(format!(
                "{wrapper} did not fetch {} from the local server",
                archive_name(&self.target)
            ));
        }
        let first = output
            .stdout
            .lines()
            .next()
            .unwrap_or_default()
            .trim()
            .to_owned();
        Ok(((), format!("{} {wrapper}: {first}", self.shell.display())))
    }

    fn audit(&self, relkit: &Path) -> Result<((), String), String> {
        let root = self.directory("onboarding")?;
        let git = |arguments: &[&str]| -> Result<(), String> {
            let output = self.child(&self.git, arguments, &root, CHILD_DEADLINE)?;
            if output.code == 0 {
                Ok(())
            } else {
                Err(format!(
                    "git {} failed: {}",
                    arguments.join(" "),
                    output.stderr.trim()
                ))
            }
        };
        git(&["init", "-q", "--template="])?;
        let readme: &[u8] = b"# Example project\n\nA synthetic audit fixture.\n";
        for (relative, bytes) in ONBOARDING.iter().copied().chain([("README.md", readme)]) {
            let path = root.join(relative);
            std::fs::write(&path, bytes)
                .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
        }
        self.directory("onboarding/.cache")?;
        git(&[
            "add",
            "--",
            "relkit.toml",
            ".betterleaks.toml",
            ".gitignore",
            "README.md",
        ])?;
        git(&[
            "-c",
            "user.name=Example Maintainer",
            "-c",
            "user.email=maintainer@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "test: create synthetic adopter",
        ])?;

        // A token of the shape the default rules know, never issued: built here so this
        // source carries no such shape.
        let credential = "synthetic-credential.txt";
        let token = format!(
            "{}{}",
            ["gh", "p_"].concat(),
            &sha256::hex_digest(b"release-kit never-issued smoke credential")[..36]
        );
        let path = root.join(credential);
        std::fs::write(&path, format!("github_token = {token}\n"))
            .map_err(|error| format!("cannot write {}: {error}", path.display()))?;
        let found = self.child(relkit, &["audit"], &root, AUDIT_DEADLINE);
        std::fs::remove_file(&path)
            .map_err(|error| format!("cannot remove {}: {error}", path.display()))?;
        let found = found?;
        let text = format!("{}\n{}", found.stdout, found.stderr);
        if found.code != 1 || !text.contains("github-pat") || !text.contains(credential) {
            return Err(format!(
                "the audit of a synthetic credential exited {} without naming github-pat in {credential}: {}",
                found.code,
                found.stderr.trim()
            ));
        }
        let clean = self.child(relkit, &["audit"], &root, AUDIT_DEADLINE)?;
        if clean.code != 0 {
            return Err(format!(
                "the audit without the credential exited {}: {}",
                clean.code,
                clean.stderr.trim()
            ));
        }
        // The verdict line, from either stream, else the last line written.
        let summary = |output: &Output| {
            let text = format!("{}\n{}", output.stdout, output.stderr);
            let lines: Vec<&str> = text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect();
            lines
                .iter()
                .rev()
                .find(|line| line.starts_with("relkit audit: "))
                .or(lines.last())
                .copied()
                .unwrap_or_default()
                .to_owned()
        };
        // A download that needed another attempt passes, so its report would vanish with the
        // stderr of a passing audit: it stays visible as a warning of the run.
        let retried: Vec<&str> = [&found, &clean]
            .into_iter()
            .flat_map(|output| retried_downloads(&output.stderr))
            .collect();
        for line in &retried {
            println!("::warning::{}", workflow_escaped(line));
        }
        let mut detail = format!("found: {}; clean: {}", summary(&found), summary(&clean));
        if !retried.is_empty() {
            detail.push_str(&format!(
                "; {} engine download attempt(s) failed and were tried again",
                retried.len()
            ));
        }
        Ok(((), detail))
    }
}

/// The lines in which `relkit audit` reports a failed engine download it tries again.
fn retried_downloads(stderr: &str) -> impl Iterator<Item = &str> {
    stderr
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("relkit audit: download of ") && line.contains(" failed: "))
}

/// `text` as the message of a GitHub Actions workflow command.
fn workflow_escaped(text: &str) -> String {
    text.replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOWS: &str = "x86_64-pc-windows-msvc";
    const LINUX: &str = "x86_64-unknown-linux-gnu";

    fn targets() -> Vec<String> {
        [
            LINUX,
            "aarch64-unknown-linux-gnu",
            "x86_64-apple-darwin",
            "aarch64-apple-darwin",
            WINDOWS,
        ]
        .map(str::to_owned)
        .to_vec()
    }

    fn digest(seed: char) -> String {
        seed.to_string().repeat(64)
    }

    #[test]
    fn the_targets_are_dist_s_and_name_the_eight_release_files() {
        assert_eq!(dist_targets(DIST_WORKSPACE).expect("targets"), targets());
        let names: Vec<String> = expected_assets(&targets()).into_iter().collect();
        assert_eq!(
            names,
            [
                "relkit-aarch64-apple-darwin.tar.gz",
                "relkit-aarch64-unknown-linux-gnu.tar.gz",
                "relkit-installer.ps1",
                "relkit-installer.sh",
                "relkit-x86_64-apple-darwin.tar.gz",
                "relkit-x86_64-pc-windows-msvc.zip",
                "relkit-x86_64-unknown-linux-gnu.tar.gz",
                "sha256.sum",
            ]
        );
        // `release bundle` and `prepare` hold the candidate to `[release] assets`, so
        // a set that differs fails only after a full CI run.
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../relkit.toml");
        let text = std::fs::read_to_string(&path).expect("this repository's relkit.toml");
        let policy: toml::Table = toml::from_str(&text).expect("a TOML policy");
        let mut declared: Vec<String> = policy["release"]["assets"]
            .as_array()
            .expect("release.assets")
            .iter()
            .map(|asset| asset.as_str().expect("an asset name").to_owned())
            .collect();
        declared.sort();
        assert_eq!(declared, names);
    }

    #[test]
    fn the_asset_set_must_be_exactly_the_release_files() {
        let exact = expected_assets(&targets());
        assert_eq!(check_assets(&exact, &targets()), Ok(()));

        let mut missing = exact.clone();
        missing.remove(PS1_INSTALLER);
        let problem = check_assets(&missing, &targets()).expect_err("missing");
        assert!(
            problem.contains("missing relkit-installer.ps1"),
            "{problem}"
        );

        let mut extra = exact.clone();
        extra.insert("relkit-x86_64-pc-windows-msvc.zip.sha256".to_owned());
        let problem = check_assets(&extra, &targets()).expect_err("extra");
        assert!(
            problem.contains("not a release file: relkit-x86_64-pc-windows-msvc.zip.sha256"),
            "{problem}"
        );

        // The directory `release prepare --ci-run` smokes: the files and the manifest
        // `release bundle` wrote beside them.
        let mut downloaded = exact.clone();
        downloaded.insert("relkit-candidate.json".to_owned());
        assert_eq!(check_assets(&downloaded, &targets()), Ok(()));
        // A directory of that name is no manifest.
        let mut directory = exact.clone();
        directory.insert("relkit-candidate.json/".to_owned());
        let problem = check_assets(&directory, &targets()).expect_err("directory");
        assert!(
            problem.contains("not a release file: relkit-candidate.json/"),
            "{problem}"
        );
    }

    #[test]
    fn sha256_sum_is_read_in_the_form_dist_writes() {
        // `<hex> *<file>` lines, then the empty last line dist adds.
        let text = format!(
            "{} *relkit-{WINDOWS}.zip\n{} *relkit-{LINUX}.tar.gz\n\n",
            digest('a'),
            digest('b')
        );
        let sums = read_sums(&text).expect("dist's form");
        assert_eq!(sums.len(), 2);
        assert_eq!(sums[&format!("relkit-{WINDOWS}.zip")], digest('a'));
        assert_eq!(sums[&format!("relkit-{LINUX}.tar.gz")], digest('b'));

        for (bad, expected) in [
            (
                format!("{}  relkit-x.zip\n", digest('a')),
                "is not `<sha256> *<file>`",
            ),
            (
                format!("{} *relkit-x.zip\n", "A".repeat(64)),
                "lowercase SHA-256",
            ),
            (
                format!(
                    "{} *relkit-x.zip\n",
                    digest('a').get(1..).unwrap_or_default()
                ),
                "lowercase SHA-256",
            ),
            (
                format!("{} *dir/relkit-x.zip\n", digest('a')),
                "names no plain file",
            ),
            (
                format!("{0} *relkit-x.zip\n\n{0} *relkit-y.zip\n", digest('a')),
                "follows an empty line",
            ),
            (
                format!("{0} *relkit-x.zip\n{0} *relkit-x.zip\n", digest('a')),
                "twice",
            ),
        ] {
            let problem = read_sums(&bad).expect_err(&bad);
            assert!(problem.contains(expected), "{bad:?}: {problem}");
        }
    }

    fn archives() -> BTreeMap<String, String> {
        BTreeMap::from([
            (format!("relkit-{WINDOWS}.zip"), digest('a')),
            (format!("relkit-{LINUX}.tar.gz"), digest('b')),
        ])
    }

    #[test]
    fn each_archive_must_match_its_line_and_no_other_relkit_line_may_exist() {
        let lines = |extra: &str| {
            read_sums(&format!(
                "{} *relkit-{WINDOWS}.zip\n{} *relkit-{LINUX}.tar.gz\n{extra}\n",
                digest('a'),
                digest('b')
            ))
            .expect("sums")
        };
        assert_eq!(check_sums(&lines(""), &archives()), Ok(()));
        // A line for a file outside the relkit-* archives, such as dist's source
        // tarball, is not the release's concern.
        let source = format!("{} *source.tar.gz\n", digest('c'));
        assert_eq!(check_sums(&lines(&source), &archives()), Ok(()));

        let npm = format!("{} *relkit-npm-package.tar.gz\n", digest('c'));
        let problem = check_sums(&lines(&npm), &archives()).expect_err("npm");
        assert!(
            problem.contains("line for relkit-npm-package.tar.gz, which is not an archive"),
            "{problem}"
        );

        let only_windows =
            read_sums(&format!("{} *relkit-{WINDOWS}.zip\n\n", digest('a'))).expect("sums");
        let problem = check_sums(&only_windows, &archives()).expect_err("missing");
        assert!(
            problem.contains(&format!("no line for relkit-{LINUX}.tar.gz")),
            "{problem}"
        );

        let mut changed = archives();
        changed.insert(format!("relkit-{WINDOWS}.zip"), digest('d'));
        let problem = check_sums(&lines(""), &changed).expect_err("changed");
        assert!(
            problem.contains(&format!(
                "relkit-{WINDOWS}.zip has SHA-256 {}, sha256.sum says {}",
                digest('d'),
                digest('a')
            )),
            "{problem}"
        );
    }

    fn member(name: &str, kind: Kind) -> Member {
        Member {
            name: name.to_owned(),
            kind,
        }
    }

    /// `members` and the license files of the archive of `target`.
    fn licensed(target: &str, members: &[Member]) -> Vec<Member> {
        let mut all = members.to_vec();
        let directory = if is_windows_target(target) {
            String::new()
        } else {
            format!("relkit-{target}/")
        };
        all.push(member(&format!("{directory}LICENSE"), Kind::File));
        all.push(member(
            &format!("{directory}THIRD-PARTY-LICENSES.md"),
            Kind::File,
        ));
        all
    }

    #[test]
    fn archives_in_the_release_layout_pass() {
        let tar = [
            member(&format!("relkit-{LINUX}/"), Kind::Directory),
            member(&format!("relkit-{LINUX}/relkit"), Kind::File),
            member(&format!("relkit-{LINUX}/README.md"), Kind::File),
        ];
        assert_eq!(check_layout(LINUX, &licensed(LINUX, &tar)), Ok(()));
        let zip = [
            member("CHANGELOG.md", Kind::File),
            member("relkit.exe", Kind::File),
        ];
        assert_eq!(check_layout(WINDOWS, &licensed(WINDOWS, &zip)), Ok(()));
    }

    #[test]
    fn an_archive_without_its_license_files_fails_the_layout() {
        let tar = [
            member(&format!("relkit-{LINUX}/relkit"), Kind::File),
            member(&format!("relkit-{LINUX}/LICENSE"), Kind::File),
        ];
        let problem = check_layout(LINUX, &tar).expect_err("no notices");
        assert!(
            problem.ends_with(&format!(
                "has no relkit-{LINUX}/THIRD-PARTY-LICENSES.md as a regular file"
            )),
            "{problem}"
        );
        let zip = [member("relkit.exe", Kind::File)];
        let problem = check_layout(WINDOWS, &zip).expect_err("no license files");
        assert!(
            problem.ends_with("has no LICENSE, THIRD-PARTY-LICENSES.md as a regular file"),
            "{problem}"
        );
        // In the wrong place, or as a directory, a license file is still missing.
        let zip = [
            member("relkit.exe", Kind::File),
            member("LICENSE", Kind::File),
            member("docs/THIRD-PARTY-LICENSES.md", Kind::File),
        ];
        let problem = check_layout(WINDOWS, &zip).expect_err("misplaced notices");
        assert!(
            problem.ends_with("has no THIRD-PARTY-LICENSES.md as a regular file"),
            "{problem}"
        );
        let tar = [
            member(&format!("relkit-{LINUX}/relkit"), Kind::File),
            member(&format!("relkit-{LINUX}/LICENSE"), Kind::File),
            member(
                &format!("relkit-{LINUX}/THIRD-PARTY-LICENSES.md/"),
                Kind::Directory,
            ),
        ];
        assert!(check_layout(LINUX, &tar).is_err());
    }

    #[test]
    fn a_misplaced_member_fails_the_layout() {
        // The executable at the tar's root instead of in its directory.
        let tar = [
            member("relkit", Kind::File),
            member(&format!("relkit-{LINUX}/README.md"), Kind::File),
        ];
        let problem = check_layout(LINUX, &tar).expect_err("root executable");
        assert!(
            problem.contains(&format!("has no relkit-{LINUX}/relkit")),
            "{problem}"
        );

        // A second executable beside the right one, and a member outside the directory.
        let tar = [
            member(&format!("relkit-{LINUX}/relkit"), Kind::File),
            member(&format!("relkit-{LINUX}/bin/relkit"), Kind::File),
            member("README.md", Kind::File),
        ];
        let problem = check_layout(LINUX, &licensed(LINUX, &tar)).expect_err("misplaced");
        assert!(
            problem.ends_with(&format!("layout: relkit-{LINUX}/bin/relkit, README.md")),
            "{problem}"
        );

        // A ZIP holding its files in a directory, as a tar.gz does.
        let zip = [
            member(&format!("relkit-{WINDOWS}/"), Kind::Directory),
            member(&format!("relkit-{WINDOWS}/relkit.exe"), Kind::File),
        ];
        let problem = check_layout(WINDOWS, &zip).expect_err("zip directory");
        assert!(problem.contains("has no relkit.exe"), "{problem}");
        let zip = [
            member("relkit.exe", Kind::File),
            member("docs/README.md", Kind::File),
        ];
        let problem =
            check_layout(WINDOWS, &licensed(WINDOWS, &zip)).expect_err("zip subdirectory");
        assert!(problem.ends_with("layout: docs/README.md"), "{problem}");

        // The executable's name on a directory or a link.
        let tar = [member(&format!("relkit-{LINUX}/relkit"), Kind::Other)];
        let problem = check_layout(LINUX, &tar).expect_err("link");
        assert!(problem.contains("is not a regular file"), "{problem}");
    }

    #[test]
    fn pathext_gives_the_extensions_a_windows_shell_tries() {
        assert_eq!(
            extensions(Some(OsStr::new(".COM;.EXE;;.PY "))),
            [".COM", ".EXE", ".PY"]
        );
        assert_eq!(extensions(None), [".COM", ".EXE", ".BAT", ".CMD"]);
    }

    fn directory_with(base: &Path, name: &str, files: &[&str]) -> PathBuf {
        let directory = base.join(name);
        std::fs::create_dir_all(&directory).expect("directory");
        for file in files {
            let path = directory.join(file);
            std::fs::write(&path, b"#!/bin/sh\n").expect("file");
            make_executable(&path).expect("mode");
        }
        directory
    }

    #[test]
    fn the_windows_filter_drops_every_directory_a_python_name_runs_from() {
        let scratch = tempfile::tempdir().expect("scratch");
        let base = scratch.path();
        let lookup = Lookup {
            windows: true,
            extensions: extensions(Some(OsStr::new(".COM;.EXE;.BAT;.CMD;.PY"))),
        };
        // Each file is spelled as PATHEXT spells its extension, so that the lookup finds
        // it on a file system that tells case apart too, as the Linux run of this test's
        // Windows lookup has.
        let git = directory_with(base, "git", &["git.EXE"]);
        let installed = directory_with(base, "python313", &["python.EXE", "pythonw.EXE"]);
        let launcher = directory_with(base, "windows", &["py.EXE", "notepad.EXE"]);
        let script = directory_with(base, "scripts", &["python3.CMD"]);
        let bare = directory_with(base, "bare", &["python3"]);
        let apps = directory_with(&base.join("Microsoft"), "WindowsApps", &["winget.EXE"]);
        let empty = PathBuf::new();
        let path = vec![
            installed.clone(),
            git.clone(),
            empty,
            launcher,
            script,
            bare,
            apps,
        ];

        // The control: the same lookup finds each Python on the unfiltered PATH.
        let found_in = |name: &str, path: &[PathBuf]| {
            lookup
                .find(name, path)
                .and_then(|found| found.parent().map(Path::to_path_buf))
        };
        assert_eq!(found_in("python", &path), Some(installed.clone()));
        assert_eq!(found_in("python3", &path[1..]), Some(base.join("scripts")));
        assert_eq!(found_in("py", &path), Some(base.join("windows")));
        assert!(check_no_python(&path, &lookup, None).is_err());

        let filtered = without_python(&path, &lookup);
        assert_eq!(filtered, std::slice::from_ref(&git));
        assert_eq!(check_no_python(&filtered, &lookup, None), Ok(()));
        assert_eq!(found_in("git", &filtered), Some(git.clone()));
    }

    #[test]
    fn on_unix_only_the_stubs_may_answer_a_python_name() {
        let scratch = tempfile::tempdir().expect("scratch");
        let base = scratch.path();
        let lookup = Lookup {
            windows: false,
            extensions: Vec::new(),
        };
        let system = directory_with(base, "usr-bin", &["python3", "git", "sh"]);
        let stubs = base.join("stubs");
        write_stubs(&stubs).expect("stubs");
        let stub = std::fs::read_to_string(stubs.join("python3")).expect("stub");
        assert!(stub.contains(MARKER) && stub.contains("exit 127"), "{stub}");

        let path = vec![stubs.clone(), system.clone()];
        assert_eq!(lookup.find("python3", &path), Some(stubs.join("python3")));
        assert_eq!(check_no_python(&path, &lookup, Some(&stubs)), Ok(()));
        assert_eq!(lookup.find("git", &path), Some(system.join("git")));

        // Without the stubs first, the system's Python answers.
        let problem = check_no_python(&path[1..], &lookup, Some(&stubs)).expect_err("python");
        assert!(problem.contains("python3 is"), "{problem}");
        let problem = check_no_python(&[system, stubs.clone()], &lookup, Some(&stubs))
            .expect_err("stubs last");
        assert!(problem.contains("python3 is"), "{problem}");
    }

    #[test]
    fn a_version_is_named_as_a_whole_word() {
        let line = "release-kit 1.0.0-pilot (Betterleaks 1.8.1, Lychee 0.24.2)\n";
        assert!(names_version(line, "1.0.0-pilot"));
        assert!(!names_version(line, "1.0.0"));
        assert!(!names_version("release-kit 1.0.0-pilot2", "1.0.0-pilot"));
    }

    #[test]
    fn a_retried_engine_download_is_kept_as_a_workflow_warning() {
        let stderr = "relkit audit: download of lychee-aarch64-unknown-linux-gnu.tar.gz, \
                      attempt 1 of 3, failed: SHA-256 mismatch (received 4096 bytes from \
                      release-assets.githubusercontent.com); trying again in 1s\n\
                      relkit audit: 100% of the files checked\n\
                      relkit audit: no findings\n";
        let retried: Vec<&str> = retried_downloads(stderr).collect();
        assert_eq!(retried.len(), 1, "{retried:?}");
        assert!(retried[0].contains("attempt 1 of 3"), "{}", retried[0]);
        assert_eq!(retried_downloads("relkit audit: no findings\n").count(), 0);
        assert_eq!(
            workflow_escaped("100% done\r\nnext"),
            "100%25 done%0D%0Anext"
        );
    }

    #[test]
    fn the_host_runs_the_archive_of_its_own_target_or_windows_x64() {
        let host = host_archive_target();
        assert!(targets().contains(&host), "{host}");
        assert_ne!(host, "aarch64-pc-windows-msvc");
    }
}
