//! The world one case runs in: a scratch directory, an environment isolated from the
//! machine, and the fixture repository built from the case's data.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::case::{ArchiveSeed, Fixture, GitFile};
use crate::matching;
use crate::mirror::Served;
use crate::pin_layout;
use crate::process;
use crate::sha256;

/// Variables passed through from the runner's environment, because a process cannot
/// start or find its tools without them. Everything else is dropped, so nothing the
/// machine sets (`RELKIT_*`, `GIT_*`, a global hooks path) reaches the command.
const PASSED_THROUGH: &[&str] = if cfg!(windows) {
    &[
        "PATH",
        "PATHEXT",
        "SYSTEMROOT",
        "WINDIR",
        "COMSPEC",
        "SYSTEMDRIVE",
        "NUMBER_OF_PROCESSORS",
        "PROCESSOR_ARCHITECTURE",
    ]
} else {
    &["PATH"]
};

/// Prefix of variables passed to the executable under test, to configure a shim.
pub const UNDER_TEST_PREFIX: &str = "RELKIT_UNDER_TEST_";

/// Directory holding the engine archives cases copy, laid out as relkit's cache.
pub const ENGINE_SOURCE: &str = "RELKIT_CONFORMANCE_ENGINES";

/// The scratch tree of one case, removed when dropped.
pub struct Scratch {
    _directory: tempfile::TempDir,
    pub base: PathBuf,
    pub home: PathBuf,
    pub tmp: PathBuf,
    pub root: PathBuf,
    pub private: PathBuf,
    pub remote: PathBuf,
    pub engine_cache: PathBuf,
    environment: Vec<(OsString, OsString)>,
    /// The waited process behind `${dead_pid}`, kept with its handle for the case's
    /// lifetime.
    dead_pid: std::sync::OnceLock<Result<(u32, std::process::Child), String>>,
}

impl Scratch {
    /// A scratch directory below the canonical temporary directory, with no link in
    /// its path: relkit refuses service paths that pass through a link.
    pub fn new() -> Result<Scratch, String> {
        let temporary = dunce::canonicalize(std::env::temp_dir())
            .map_err(|error| format!("cannot resolve the temporary directory: {error}"))?;
        let directory = tempfile::Builder::new()
            .prefix("relkit-conformance-")
            .tempdir_in(&temporary)
            .map_err(|error| format!("cannot create a scratch directory: {error}"))?;
        let base = dunce::canonicalize(directory.path())
            .map_err(|error| format!("cannot resolve the scratch directory: {error}"))?;
        let home = base.join("home");
        let tmp = base.join("tmp");
        for directory in [&home, &tmp] {
            std::fs::create_dir_all(directory)
                .map_err(|error| format!("cannot create {}: {error}", directory.display()))?;
        }
        // No automatic maintenance: recent Git starts it detached after a commit, a
        // fetch or a push into the scratch remote, and a case's verdict must not depend
        // on whether that process still holds a runner's inherited descriptors.
        let global_config = home.join("gitconfig");
        std::fs::write(
            &global_config,
            "[maintenance]\n\tauto = false\n[gc]\n\tauto = 0\n",
        )
        .map_err(|error| format!("cannot write {}: {error}", global_config.display()))?;
        let mut environment: Vec<(OsString, OsString)> = std::env::vars_os()
            .filter(|(name, _)| {
                let name = name.to_string_lossy();
                PASSED_THROUGH
                    .iter()
                    .any(|kept| name.eq_ignore_ascii_case(kept))
                    || name.starts_with(UNDER_TEST_PREFIX)
            })
            .collect();
        // Git finds no repository above the scratch directory, and so no pin a relkit
        // there would hand the command to: a check may keep its temporary files inside a
        // repository, as one that keeps service files inside its project does.
        let isolated: [(&str, &Path); 10] = [
            ("GIT_CEILING_DIRECTORIES", &temporary),
            ("HOME", &home),
            ("USERPROFILE", &home),
            ("APPDATA", &home),
            ("LOCALAPPDATA", &home),
            ("XDG_CONFIG_HOME", &home),
            ("GIT_CONFIG_GLOBAL", &global_config),
            ("TMPDIR", &tmp),
            ("TEMP", &tmp),
            ("TMP", &tmp),
        ];
        for (name, value) in isolated {
            environment.push((name.into(), value.into()));
        }
        environment.push(("GIT_CONFIG_NOSYSTEM".into(), "1".into()));
        environment.push(("GIT_TERMINAL_PROMPT".into(), "0".into()));
        Ok(Scratch {
            root: base.join("repository"),
            private: base.join("private"),
            remote: base.join("remote.git"),
            engine_cache: base.join("engines"),
            _directory: directory,
            base,
            home,
            tmp,
            environment,
            dead_pid: std::sync::OnceLock::new(),
        })
    }

    /// `${dead_pid}`: the identity of a process this case started and waited for, so it
    /// names no running process, as a stale lock's owner does.
    ///
    /// The waited child is kept until the scratch is dropped. On Windows its open handle
    /// keeps the process object, and the system gives a process ID to another process
    /// only once every handle to the old one is closed; without it a busy machine handed
    /// the ID to a new process between the lock being seeded and `release unlock`, which
    /// then refused the lock as held. The process still reads as ended: its exit code is
    /// not `STILL_ACTIVE`. POSIX systems reuse an ID only after the counter wraps.
    pub fn dead_pid(&self) -> Result<u32, String> {
        self.dead_pid
            .get_or_init(|| {
                let mut child = std::process::Command::new("git")
                    .arg("--version")
                    .stdout(std::process::Stdio::null())
                    .spawn()
                    .map_err(|error| format!("cannot start a process for a dead pid: {error}"))?;
                child
                    .wait()
                    .map_err(|error| format!("cannot wait for a process: {error}"))?;
                Ok((child.id(), child))
            })
            .as_ref()
            .map(|(pid, _)| *pid)
            .map_err(Clone::clone)
    }

    /// The isolated environment every process of the case starts from.
    pub fn environment(&self) -> &[(OsString, OsString)] {
        &self.environment
    }

    /// Run Git in `directory` with the isolated environment and a fixed identity.
    pub fn git(
        &self,
        directory: &Path,
        arguments: &[&str],
        stdin: Option<&str>,
    ) -> Result<String, String> {
        self.git_as(directory, arguments, stdin, None)
    }

    /// Run Git as `git` does, with `identity` (`Name <email>`) as the author and the
    /// committer instead of the fixed one.
    fn git_as(
        &self,
        directory: &Path,
        arguments: &[&str],
        stdin: Option<&str>,
        identity: Option<&str>,
    ) -> Result<String, String> {
        let (name, email) = match identity {
            None => ("Example Maintainer", "maintainer@example.invalid"),
            Some(identity) => identity
                .strip_suffix('>')
                .and_then(|rest| rest.split_once(" <"))
                .ok_or_else(|| format!("author {identity:?} is not `Name <email>`"))?,
        };
        let mut environment = self.environment.clone();
        environment.extend(
            [
                ("GIT_AUTHOR_NAME", name),
                ("GIT_AUTHOR_EMAIL", email),
                ("GIT_COMMITTER_NAME", name),
                ("GIT_COMMITTER_EMAIL", email),
                ("GIT_AUTHOR_DATE", "1767225600 +0000"),
                ("GIT_COMMITTER_DATE", "1767225600 +0000"),
            ]
            .map(|(name, value)| (name.into(), value.into())),
        );
        let output = process::run(Path::new("git"), arguments, directory, &environment, stdin)?;
        if output.code != 0 {
            return Err(format!(
                "git {} failed with exit {}: {}",
                arguments.join(" "),
                output.code,
                output.stderr.trim()
            ));
        }
        Ok(output.stdout.trim().to_owned())
    }

    /// Build the fixture the case describes.
    pub fn build(&self, fixture: &Fixture) -> Result<(), String> {
        self.build_serving(fixture, None)
    }

    /// Build the fixture the case describes, with `served`, the mirror a case with
    /// `fixture.mirror` runs against, for the parts that name its archive.
    pub fn build_serving(&self, fixture: &Fixture, served: Option<&Served>) -> Result<(), String> {
        let branch = fixture.branch.as_deref().unwrap_or("main");
        std::fs::create_dir_all(&self.root).map_err(|error| error.to_string())?;
        self.git(&self.root, &["init", "-q", "-b", branch], None)?;
        for (key, value) in &fixture.config {
            let value = self.expand(value)?;
            self.git(
                &self.root,
                &["config", "--local", "--add", key, &value],
                None,
            )?;
        }
        if fixture.remote {
            let remote = self.remote.to_string_lossy().into_owned();
            self.git(
                &self.base,
                &["init", "-q", "--bare", "-b", branch, &remote],
                None,
            )?;
            self.git(&self.root, &["remote", "add", "origin", &remote], None)?;
        }
        for (relative, text) in &fixture.private {
            write(&self.private, relative, text)?;
        }
        for (relative, digits) in &fixture.private_hex {
            let bytes = decode_hex(digits)
                .map_err(|problem| format!("private hex file {relative}: {problem}"))?;
            write(&self.private, relative, bytes)?;
        }
        for (relative, text) in &fixture.outside {
            write(&self.base, relative, text)?;
        }
        for (name, seed) in &fixture.engines {
            self.seed_engine(name, &seed.version, seed.archives)?;
        }
        if fixture.pin_layout {
            let served = served.ok_or("pin_layout names the mirror's archive: it needs mirror")?;
            pin_layout::write(&self.root, &served.packed)?;
        }
        if fixture.zipapp {
            crate::zipapp::write(&self.root)?;
        }
        for commit in &fixture.commits {
            match (&commit.branch, &commit.start) {
                (Some(name), start) => self.switch(name, start.as_deref())?,
                (None, Some(_)) => return Err("a commit's start needs its branch".into()),
                (None, None) => {}
            }
            self.change(&commit.files, &commit.hex, &commit.remove)?;
            self.git(&self.root, &["add", "-A"], None)?;
            self.index_entries(&commit.index, &commit.gitlinks)?;
            self.symlinks(&commit.symlinks)?;
            self.commit(&commit.message, &commit.merge, commit.author.as_deref())?;
            if commit.push {
                self.git(
                    &self.root,
                    &["push", "-q", "--no-verify", "origin", "HEAD"],
                    None,
                )?;
            }
        }
        for tag in &fixture.tags {
            let target = tag.target.as_deref().unwrap_or("HEAD");
            self.git(
                &self.root,
                &["tag", "-a", &tag.name, "-m", &tag.message, target],
                None,
            )?;
        }
        for (name, value) in &fixture.refs {
            let name = self.expand(name)?;
            let value = self.expand(value)?;
            if value.is_empty() {
                self.git(&self.root, &["update-ref", "-d", &name], None)?;
            } else {
                self.git(&self.root, &["update-ref", &name, &value], None)?;
            }
        }
        if !fixture.pushes.is_empty() && !fixture.remote {
            return Err("pushes go to origin, which needs remote = true".into());
        }
        for refspec in &fixture.pushes {
            self.git(
                &self.root,
                &["push", "-q", "--no-verify", "origin", refspec],
                None,
            )?;
        }
        let staged = &fixture.staged;
        self.change(&staged.files, &staged.hex, &staged.remove)?;
        let paths: Vec<&str> = staged
            .files
            .keys()
            .chain(staged.hex.keys())
            .chain(&staged.remove)
            .map(String::as_str)
            .collect();
        if !paths.is_empty() {
            // By path, so nothing else in the worktree is staged, such as a file
            // committed through the index alone that the worktree never held.
            let arguments: Vec<&str> = ["add", "-A", "--"].into_iter().chain(paths).collect();
            self.git(&self.root, &arguments, None)?;
        }
        self.index_entries(&staged.index, &staged.gitlinks)?;
        self.conflicts(&staged.conflicts)?;
        let git_dir = self.root.join(".git");
        for (relative, file) in &fixture.git_dir {
            let bytes = self
                .git_file(file)
                .map_err(|problem| format!("Git directory file {relative}: {problem}"))?;
            write(&git_dir, relative, bytes)?;
            if file.executable {
                executable(&git_dir.join(relative))?;
            }
            if let Some(seconds) = file.age_seconds {
                age(&git_dir.join(relative), seconds)?;
            }
        }
        let worktree = &fixture.worktree;
        for relative in &worktree.skip_worktree {
            self.git(
                &self.root,
                &["update-index", "--skip-worktree", "--", relative],
                None,
            )?;
        }
        self.change(&worktree.files, &worktree.hex, &worktree.remove)?;
        if let Some(url) = &fixture.remote_url {
            if !fixture.remote {
                return Err("remote_url names the URL of origin, which needs remote = true".into());
            }
            self.git(&self.root, &["remote", "set-url", "origin", url], None)?;
        }
        Ok(())
    }

    /// Switch to `branch`, creating it at `start`, or at the current commit, when it
    /// does not exist yet.
    fn switch(&self, branch: &str, start: Option<&str>) -> Result<(), String> {
        let reference = format!("refs/heads/{branch}");
        let exists = self
            .git(
                &self.root,
                &["rev-parse", "--verify", "-q", &reference],
                None,
            )
            .is_ok();
        let arguments: Vec<&str> = match (exists, start) {
            (true, Some(_)) => {
                return Err(format!(
                    "branch {branch} exists already, so a start for it would not apply"
                ));
            }
            (true, None) => vec!["switch", "-q", branch],
            (false, start) => ["switch", "-q", "-c", branch]
                .into_iter()
                .chain(start)
                .collect(),
        };
        self.git(&self.root, &arguments, None)?;
        Ok(())
    }

    /// Add symbolic links to the index alone, by path, each a blob holding its target.
    fn symlinks(&self, links: &BTreeMap<String, String>) -> Result<(), String> {
        for (relative, target) in links {
            let object = self.git(&self.root, &["hash-object", "-w", "--stdin"], Some(target))?;
            let entry = format!("120000,{object},{relative}");
            self.git(
                &self.root,
                &["update-index", "--add", "--cacheinfo", &entry],
                None,
            )?;
        }
        Ok(())
    }

    /// Add text blobs and submodule entries to the index alone, by path.
    fn index_entries(
        &self,
        blobs: &BTreeMap<String, String>,
        gitlinks: &BTreeMap<String, String>,
    ) -> Result<(), String> {
        let mut entries = Vec::new();
        for (relative, text) in blobs {
            let object = self.git(&self.root, &["hash-object", "-w", "--stdin"], Some(text))?;
            entries.push(format!("100644,{object},{relative}"));
        }
        entries.extend(
            gitlinks
                .iter()
                .map(|(relative, object)| format!("160000,{object},{relative}")),
        );
        for entry in entries {
            self.git(
                &self.root,
                &["update-index", "--add", "--cacheinfo", &entry],
                None,
            )?;
        }
        Ok(())
    }

    /// Leave paths unmerged: drop any stage-0 entry and record each text at stages 1, 2
    /// and 3, as a merge that stopped on a conflict leaves the index.
    fn conflicts(&self, conflicts: &BTreeMap<String, [String; 3]>) -> Result<(), String> {
        let mut entries = String::new();
        for (relative, texts) in conflicts {
            entries.push_str(&format!("0 {}\t{relative}\n", "0".repeat(40)));
            for (stage, text) in (1..).zip(texts) {
                let object = self.git(&self.root, &["hash-object", "-w", "--stdin"], Some(text))?;
                entries.push_str(&format!("100644 {object} {stage}\t{relative}\n"));
            }
        }
        if !entries.is_empty() {
            self.git(
                &self.root,
                &["update-index", "--index-info"],
                Some(&entries),
            )?;
        }
        Ok(())
    }

    /// The bytes of one Git directory file, its placeholders expanded.
    fn git_file(&self, file: &GitFile) -> Result<Vec<u8>, String> {
        let text = match (&file.text, &file.guard, &file.hex, &file.copy) {
            (Some(text), None, None, None) => text.clone(),
            (None, Some(name), None, None) => {
                let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("guards")
                    .join(name);
                // A native hook pins nothing, and its `${0%/*}` is the shell's.
                if name.starts_with("native-") {
                    return std::fs::read(&path)
                        .map_err(|error| format!("cannot read {}: {error}", path.display()));
                }
                std::fs::read_to_string(&path)
                    .map_err(|error| format!("cannot read {}: {error}", path.display()))?
            }
            (None, None, Some(digits), None) => return decode_hex(digits),
            (None, None, None, Some(relative)) => {
                let path = self.root.join(relative);
                return std::fs::read(&path)
                    .map_err(|error| format!("cannot copy {}: {error}", path.display()));
            }
            _ => return Err("name exactly one of text, guard, hex and copy".to_owned()),
        };
        self.expand_with_digests(&text).map(String::into_bytes)
    }

    /// Expand a fixture value as [`Scratch::expand`] does, `${sha256:PATH}`, the
    /// digest of the repository file PATH as it is now, in lowercase hexadecimal, and
    /// `${root_json}`, the root as it reads inside a JSON string.
    pub fn expand_with_digests(&self, text: &str) -> Result<String, String> {
        let mut resolve = |name: &str, argument: Option<&str>| match (name, argument) {
            // Inside a JSON string a `\` of a Windows path is written twice.
            ("root_json", None) => Ok(Some(self.root.to_string_lossy().replace('\\', "\\\\"))),
            ("sha256", Some(relative)) => {
                let path = self.root.join(relative);
                let bytes = std::fs::read(&path)
                    .map_err(|error| format!("cannot hash {}: {error}", path.display()))?;
                Ok(Some(sha256::hex_digest(&bytes)))
            }
            _ => {
                let placeholder = match argument {
                    Some(argument) => format!("${{{name}:{argument}}}"),
                    None => format!("${{{name}}}"),
                };
                self.expand(&placeholder)
                    .map(Some)
                    .map_err(|error| format!("{placeholder} in a fixture file: {error}"))
            }
        };
        matching::expand(text, &mut resolve)
    }

    /// Write text and hexadecimal files and remove others, below the repository.
    fn change(
        &self,
        files: &BTreeMap<String, String>,
        hex: &BTreeMap<String, String>,
        remove: &[String],
    ) -> Result<(), String> {
        for (relative, text) in files {
            write(&self.root, relative, text)?;
        }
        for (relative, digits) in hex {
            let bytes =
                decode_hex(digits).map_err(|problem| format!("hex file {relative}: {problem}"))?;
            write(&self.root, relative, bytes)?;
        }
        for relative in remove {
            let path = self.root.join(relative);
            std::fs::remove_file(&path)
                .map_err(|error| format!("cannot remove {}: {error}", path.display()))?;
        }
        Ok(())
    }

    /// Expand the path and revision placeholders of a fixture value (`${rev:SPEC}`,
    /// `${short:SPEC}`, `${zero}`), the spellings of the root ([`root_spellings`]) and
    /// `${dead_pid}`, `${live_pid}` and `${hostname}`; any other is refused. A revision
    /// names what the fixture has built when the value is used.
    pub fn expand(&self, value: &str) -> Result<String, String> {
        let (lower_drive, backslashes) = root_spellings(&self.root);
        let paths: [(&str, &Path); 4] = [
            ("scratch", &self.base),
            ("root", &self.root),
            ("private", &self.private),
            ("home", &self.home),
        ];
        let mut resolve = |name: &str, argument: Option<&str>| match (name, argument) {
            ("zero", None) => Ok(Some("0".repeat(40))),
            ("root_lower_drive", None) => Ok(Some(lower_drive.clone())),
            ("root_backslashes", None) => Ok(Some(backslashes.clone())),
            ("dead_pid", None) => self.dead_pid().map(|pid| Some(pid.to_string())),
            ("live_pid", None) => Ok(Some(std::process::id().to_string())),
            ("hostname", None) => hostname().map(Some),
            ("rev" | "short", Some(spec)) => {
                let full = self.git(&self.root, &["rev-parse", "--verify", spec], None)?;
                Ok(Some(if name == "short" {
                    full[..12].to_owned()
                } else {
                    full
                }))
            }
            _ => match paths
                .iter()
                .find(|(known, _)| argument.is_none() && *known == name)
            {
                Some((_, path)) => Ok(Some(path.to_string_lossy().into_owned())),
                None => Err(format!(
                    "unknown placeholder ${{{name}}} in a fixture value"
                )),
            },
        };
        matching::expand(value, &mut resolve)
    }

    /// Commit the staged index with plumbing, which runs no hook at all, on top of
    /// `HEAD` and the `merge` parents, as `author` when given.
    fn commit(&self, message: &str, merge: &[String], author: Option<&str>) -> Result<(), String> {
        let tree = self.git(&self.root, &["write-tree"], None)?;
        let mut parents: Vec<String> = self
            .git(&self.root, &["rev-parse", "--verify", "-q", "HEAD"], None)
            .ok()
            .into_iter()
            .collect();
        for spec in merge {
            let commit = format!("{spec}^{{commit}}");
            parents.push(self.git(&self.root, &["rev-parse", "--verify", &commit], None)?);
        }
        let mut arguments = vec!["commit-tree", tree.as_str()];
        for parent in &parents {
            arguments.extend(["-p", parent.as_str()]);
        }
        let message = if message.ends_with('\n') {
            message.to_owned()
        } else {
            format!("{message}\n")
        };
        let commit = self.git_as(&self.root, &arguments, Some(&message), author)?;
        self.git(&self.root, &["update-ref", "HEAD", &commit], None)?;
        Ok(())
    }

    /// Copy the archives of one engine version into the case's engine cache.
    ///
    /// The source is laid out as relkit's own cache. Only archives are copied, never an
    /// unpacked executable, so the command under test has to verify and unpack them.
    fn seed_engine(&self, name: &str, version: &str, seed: ArchiveSeed) -> Result<(), String> {
        let source_root = engine_source()?;
        let source = source_root.join(name).join(version);
        let destination = self.engine_cache.join(name).join(version);
        std::fs::create_dir_all(&destination).map_err(|error| error.to_string())?;
        let mut copied = 0;
        for entry in std::fs::read_dir(&source).into_iter().flatten().flatten() {
            let file_name = entry.file_name().to_string_lossy().into_owned();
            if !(file_name.ends_with(".zip") || file_name.ends_with(".tar.gz")) {
                continue;
            }
            let mut bytes = std::fs::read(entry.path())
                .map_err(|error| format!("cannot read {}: {error}", entry.path().display()))?;
            if seed == ArchiveSeed::Tampered {
                bytes.push(0);
            }
            std::fs::write(destination.join(&file_name), bytes)
                .map_err(|error| error.to_string())?;
            copied += 1;
        }
        if copied == 0 {
            return Err(format!(
                "no {name} {version} archive in {}: this case needs the official archives. \
                 Run `python tools/provision_engines.py` to provision the pinned engines \
                 into the cache relkit uses for this repository, or point {ENGINE_SOURCE} \
                 at a directory laid out as relkit's engine cache",
                source.display()
            ));
        }
        Ok(())
    }
}

/// `${root_lower_drive}` and `${root_backslashes}`: the repository root with its drive
/// letter in lowercase and `/` between names, and with `\` between names, as a caller
/// may spell `--root` on Windows. Elsewhere both are the root as it is.
pub fn root_spellings(root: &Path) -> (String, String) {
    let native = root.to_string_lossy().into_owned();
    if !cfg!(windows) {
        return (native.clone(), native);
    }
    let mut lower = native.replace('\\', "/");
    if lower.as_bytes().get(1) == Some(&b':') {
        lower[..1].make_ascii_lowercase();
    }
    (lower, native.replace('/', "\\"))
}

/// `${hostname}`: this machine's name as `hostname` prints it, which is the name a
/// release lock records for its owner.
pub fn hostname() -> Result<String, String> {
    static NAME: std::sync::OnceLock<Result<String, String>> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        let output = std::process::Command::new("hostname")
            .output()
            .map_err(|error| format!("cannot run hostname: {error}"))?;
        let name = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        if !output.status.success() || name.is_empty() {
            return Err(format!("hostname gave no name ({})", output.status));
        }
        Ok(name)
    })
    .clone()
}

/// Date a file's modification `seconds` before now.
fn age(path: &Path, seconds: u64) -> Result<(), String> {
    let when = std::time::SystemTime::now() - std::time::Duration::from_secs(seconds);
    std::fs::File::options()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(when))
        .map_err(|error| format!("cannot date {}: {error}", path.display()))
}

/// Where cases copy engine archives from: `RELKIT_CONFORMANCE_ENGINES`, else the cache
/// relkit itself would use for this repository (`RELKIT_CACHE_DIR`, else its
/// `.cache/release-kit`). It is only read.
pub fn engine_source() -> Result<PathBuf, String> {
    for name in [ENGINE_SOURCE, "RELKIT_CACHE_DIR"] {
        if let Some(value) = std::env::var_os(name).filter(|value| !value.is_empty()) {
            let path = PathBuf::from(value);
            if !path.is_absolute() {
                return Err(format!(
                    "{name} must be an absolute path, not {}",
                    path.display()
                ));
            }
            return Ok(path);
        }
    }
    Ok(Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(".cache/release-kit"))
}

fn write(base: &Path, relative: &str, bytes: impl AsRef<[u8]>) -> Result<(), String> {
    let path = base.join(relative);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(&path, bytes)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))
}

/// Give `path` mode 0755, as an installed hook has; Windows has no such bit.
fn executable(path: &Path) -> Result<(), String> {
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

/// Bytes from hexadecimal digits; whitespace between them is ignored.
fn decode_hex(text: &str) -> Result<Vec<u8>, String> {
    let digits: Vec<u8> = text
        .bytes()
        .filter(|byte| !byte.is_ascii_whitespace())
        .collect();
    if !digits.len().is_multiple_of(2) {
        return Err("an odd number of hexadecimal digits".to_owned());
    }
    digits
        .chunks(2)
        .map(|pair| {
            let pair = std::str::from_utf8(pair).map_err(|error| error.to_string())?;
            u8::from_str_radix(pair, 16).map_err(|_| format!("{pair:?} is not hexadecimal"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::decode_hex;

    #[test]
    fn hexadecimal_files_decode_and_refuse_malformed_digits() {
        assert_eq!(
            decode_hex("50 4b\n0304").unwrap(),
            vec![0x50, 0x4b, 0x03, 0x04]
        );
        assert!(decode_hex("504").is_err());
        assert!(decode_hex("zz").is_err());
    }
}
