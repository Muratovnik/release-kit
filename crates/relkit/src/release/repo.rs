//! The repository a release is coordinated in, read through Git: that it is a complete,
//! project-local checkout, the identity of its remote, the remote's refs and its own
//! tags (`release/backend.py`).
//!
//! Every child runs in the root with optional locks and replace objects off, for at most
//! its timeout. Its arguments and environment are never part of a message: they may
//! carry a credential. While a release log is set, each child's exit and output are
//! appended to it under the program's name alone, with the user information of every
//! URL in the output replaced.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::{Error, Result};
use crate::process::{self, Cancel, Options, RunError};
use crate::storage;
use crate::text::pystr;

/// How long one Git or `gh` command may take.
pub const TIMEOUT: Duration = Duration::from_secs(120);

pub(super) const REMOTE_TIMEOUT_ADVICE: &str =
    "; if it changed remote state, reconcile with `relkit release resume VERSION --publish`";

/// A child that ran to its end.
pub struct Ran {
    pub code: i64,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// What the release log keeps of a child's output.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Logged {
    /// Its standard output and standard error.
    Output,
    /// Only how it exited: its output is a file's bytes.
    ExitOnly,
}

/// The checkout at `root`, its spelling already the release root's.
pub struct Repo<'a> {
    pub root: PathBuf,
    pub cancel: &'a Cancel,
    /// The release log of the moment, which every child's output goes to.
    log: RefCell<Option<PathBuf>>,
}

/// Object names already resolved to commits; see [`Repo::commits`].
pub struct Commits<'r> {
    repo: &'r Repo<'r>,
    found: HashMap<String, String>,
}

impl Commits<'_> {
    /// The commit `name` stands for; refused, by Git, when it stands for none.
    pub fn get(&self, name: &str) -> Result<String> {
        match self.found.get(name) {
            Some(commit) => Ok(commit.clone()),
            None => self
                .repo
                .git(&["rev-parse", "--verify", &format!("{name}^{{commit}}")]),
        }
    }
}

impl<'a> Repo<'a> {
    pub fn new(root: PathBuf, cancel: &'a Cancel) -> Repo<'a> {
        Repo {
            root,
            cancel,
            log: RefCell::new(None),
        }
    }

    pub fn log(&self) -> Option<PathBuf> {
        self.log.borrow().clone()
    }

    /// Make `log` the release log of the moment and return the one it replaces.
    pub fn set_log(&self, log: Option<PathBuf>) -> Option<PathBuf> {
        self.log.replace(log)
    }

    /// Run `program` with `arguments` in the root and return how it ended; a timeout is
    /// pending work, as the reference reports it, and an interruption stops the command.
    pub fn run(&self, program: &str, arguments: &[&str], timeout: Duration) -> Result<Ran> {
        self.run_logged(program, arguments, timeout, Logged::Output)
    }

    /// [`Repo::run`], the log keeping of the child what `logged` says.
    pub fn run_logged(
        &self,
        program: &str,
        arguments: &[&str],
        timeout: Duration,
        logged: Logged,
    ) -> Result<Ran> {
        let command = self.command(program, arguments);
        self.run_command(command, program, timeout, logged)
    }

    /// `program` with `arguments` in the root, in the environment of a release's children.
    fn command(&self, program: &str, arguments: &[&str]) -> Command {
        let mut command = Command::new(program);
        command.args(arguments).current_dir(&self.root);
        child_environment(&mut command, None);
        crate::git::apart_from_the_machine(&mut command);
        command
    }

    /// Run `command`, named `program` in the log and in messages, to its end within
    /// `timeout`; its exit and, as `logged` says, its output go to the release log.
    pub fn run_command(
        &self,
        command: Command,
        program: &str,
        timeout: Duration,
        logged: Logged,
    ) -> Result<Ran> {
        let options = Options::capture(timeout, self.cancel);
        self.run_with(command, program, options, logged)
    }

    fn run_with(
        &self,
        command: Command,
        program: &str,
        options: Options,
        logged: Logged,
    ) -> Result<Ran> {
        let timeout = options.timeout;
        let finished = match process::run(command, options) {
            Ok(finished) => finished,
            Err(RunError::TimedOut) => {
                return Err(Error::Pending(format!(
                    "{program} timed out after {}s{REMOTE_TIMEOUT_ADVICE}",
                    timeout.as_secs()
                )));
            }
            Err(RunError::Spawn(error) | RunError::Io(error)) => {
                return Err(Error::Refused(format!("cannot execute {program}: {error}")));
            }
            Err(RunError::Interrupted) => return Err(Error::interrupted()),
            Err(RunError::CleanupUnconfirmed(message)) => {
                return Err(Error::CleanupUnconfirmed(message));
            }
        };
        let ran = Ran {
            code: finished.returncode(),
            stdout: finished.stdout,
            stderr: finished.stderr,
        };
        if let Some(log) = self.log() {
            // A log that cannot be written does not fail the command it records.
            let _ = append_to(&log, &record(program, &ran, logged), false);
        }
        Ok(ran)
    }

    /// The standard output of a command that must succeed, as UTF-8.
    pub fn call(&self, program: &str, arguments: &[&str]) -> Result<String> {
        self.call_with_timeout(program, arguments, TIMEOUT)
    }

    /// Standard output from a command with its own deadline.
    pub fn call_with_timeout(
        &self,
        program: &str,
        arguments: &[&str],
        timeout: Duration,
    ) -> Result<String> {
        let ran = self.run(program, arguments, timeout)?;
        if ran.code != 0 {
            return Err(Error::Refused(failed(program, arguments, ran.code)));
        }
        String::from_utf8(ran.stdout)
            .map_err(|_| Error::Refused(format!("{program} wrote output that is not UTF-8")))
    }

    /// `git` with `arguments`, its output without surrounding whitespace.
    pub fn git(&self, arguments: &[&str]) -> Result<String> {
        Ok(pystr::strip(&self.call("git", arguments)?).to_owned())
    }

    /// Refuse what makes release ancestry or ownership ambiguous: an inherited Git
    /// location, a root that is not the top level, Git metadata outside the checkout
    /// (a linked worktree), a shallow clone, replace refs or grafts.
    pub fn check(&self) -> Result<()> {
        let root = &self.root;
        let redirected: Vec<&str> = crate::owner::GIT_LOCATION_OVERRIDES
            .iter()
            .copied()
            .filter(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
            .collect();
        if !redirected.is_empty() {
            return Err(Error::Refused(format!(
                "unset Git directory/index/object overrides before coordinating a release: {}",
                redirected.join(", ")
            )));
        }
        let toplevel = resolved(Path::new(&self.git(&["rev-parse", "--show-toplevel"])?));
        if toplevel != resolved(root) {
            return Err(Error::Refused(format!(
                "--root {} is not the repository root; pass --root {}",
                root.display(),
                toplevel.display()
            )));
        }
        let metadata = root.join(".git");
        if !metadata.is_dir() {
            return Err(Error::Refused(format!(
                "{} is not a project-local Git directory (a linked worktree has a file there); \
                 run release coordination from the main checkout",
                metadata.display()
            )));
        }
        for option in ["--absolute-git-dir", "--git-common-dir"] {
            let found = resolved(&root.join(self.git(&["rev-parse", option])?));
            if found != resolved(&metadata) {
                return Err(Error::Refused(format!(
                    "Git metadata for {} resolves to {}, outside {}; release coordination \
                     needs project-local Git metadata",
                    root.display(),
                    found.display(),
                    metadata.display()
                )));
            }
        }
        if self.git(&["rev-parse", "--is-shallow-repository"])? != "false" {
            return Err(Error::Refused(format!(
                "complete Git history is required but {} is a shallow clone. In GitHub Actions, \
                 set `fetch-depth: 0` on `actions/checkout` and rerun the job. Locally, run \
                 `git fetch --unshallow` in that checkout and retry the command.",
                root.display()
            )));
        }
        if !self
            .git(&["for-each-ref", "--format=%(refname)", "refs/replace"])?
            .is_empty()
        {
            return Err(Error::Refused(format!(
                "refs/replace has entries in {}, which make release ancestry ambiguous; remove \
                 them with `git replace -d`",
                root.display()
            )));
        }
        let grafts = metadata.join("info").join("grafts");
        if grafts.exists() {
            return Err(Error::Refused(format!(
                "{} makes release ancestry ambiguous; remove the file",
                grafts.display()
            )));
        }
        Ok(())
    }

    /// Refuse unless `remote` has exactly one fetch and one push URL, both naming
    /// `expected` on github.com, and no push default adds refs to an exact-ref push.
    pub fn remote_identity(&self, remote: &str, expected: &str) -> Result<()> {
        for push in [false, true] {
            let mut arguments = vec!["remote", "get-url"];
            if push {
                arguments.push("--push");
            }
            arguments.extend(["--all", remote]);
            let listed = self.git(&arguments)?;
            let urls: Vec<&str> = pystr::splitlines(&listed);
            let kind = if push { "push" } else { "fetch" };
            if urls.len() != 1 {
                return Err(Error::Refused(format!(
                    "release requires exactly one {kind} URL for remote {remote}, found {}",
                    urls.len()
                )));
            }
            let named = github_repository(urls[0]);
            if named.is_none_or(|named| named.to_lowercase() != expected.to_lowercase()) {
                let option = if push { " --push" } else { "" };
                return Err(Error::Refused(format!(
                    "{remote} {kind} URL {} does not match release.repository {expected} on \
                     github.com; fix it with `git remote set-url{option} {remote} \
                     https://github.com/{expected}.git`",
                    without_credentials(urls[0])
                )));
            }
        }
        for key in [
            format!("remote.{remote}.mirror"),
            "push.followTags".to_owned(),
        ] {
            let ran = self.run("git", &["config", "--bool", "--get", &key], TIMEOUT)?;
            match ran.code {
                0 if pystr::strip(&String::from_utf8_lossy(&ran.stdout)) == "true" => {
                    return Err(Error::Refused(format!(
                        "{key}=true conflicts with exact release ref pushes; unset it with \
                         `git config --unset {key}` (add --global if it is set there)"
                    )));
                }
                0 | 1 => {}
                code => {
                    return Err(Error::Refused(failed(
                        "git",
                        &["config", "--bool", "--get", &key],
                        code,
                    )));
                }
            }
        }
        Ok(())
    }

    /// Every tag and branch `remote` advertises, by ref name.
    pub fn remote_refs(&self, remote: &str) -> Result<BTreeMap<String, String>> {
        let mut refs = BTreeMap::new();
        for line in self
            .git(&["ls-remote", "--tags", "--heads", remote])?
            .lines()
        {
            let (oid, name) = line.split_once('\t').ok_or_else(invalid_remote_ref)?;
            if name.contains('\t') || !is_object_id(oid) || refs.contains_key(name) {
                return Err(invalid_remote_ref());
            }
            refs.insert(name.to_owned(), oid.to_owned());
        }
        Ok(refs)
    }

    /// Every local tag and the object it names: the tag object of an annotated tag.
    pub fn local_tags(&self) -> Result<BTreeMap<String, String>> {
        let listed = self.git(&[
            "for-each-ref",
            "--format=%(refname)\t%(objectname)",
            "refs/tags",
        ])?;
        Ok(listed
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .map(|(name, oid)| (name.to_owned(), oid.to_owned()))
            .collect())
    }

    /// Every local tag's commit, peeled in one process.
    pub fn tag_commits(&self) -> Result<BTreeMap<String, String>> {
        let listed = self.call(
            "git",
            &[
                "for-each-ref",
                "--format=%(refname)\t%(objectname)\t%(*objectname)",
                "refs/tags",
            ],
        )?;
        let mut commits = BTreeMap::new();
        for line in listed.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            let [name, object, peeled] = fields[..] else {
                return Err(Error::Refused("unexpected git for-each-ref output".into()));
            };
            let commit = if peeled.is_empty() { object } else { peeled };
            commits.insert(name.to_owned(), commit.to_owned());
        }
        Ok(commits)
    }

    /// The tags reachable from `commit`.
    pub fn merged_tags(&self, commit: &str) -> Result<BTreeSet<String>> {
        let listed = self.git(&[
            "for-each-ref",
            "--format=%(refname)",
            "--merged",
            commit,
            "refs/tags",
        ])?;
        Ok(listed.lines().map(str::to_owned).collect())
    }

    /// The commits the object names `names`, full or abbreviated, stand for, looked up in
    /// one process: an entry may link hundreds. [`Commits::get`] asks Git again about a
    /// name that stands for none, whose refusal then says so.
    pub fn commits<'n>(&self, names: impl IntoIterator<Item = &'n str>) -> Result<Commits<'_>> {
        let names: Vec<&str> = names.into_iter().collect();
        let mut found = HashMap::new();
        if !names.is_empty() {
            let input: String = names
                .iter()
                .map(|name| format!("{name}^{{commit}}\n"))
                .collect();
            let mut options = Options::capture(TIMEOUT, self.cancel);
            options.stdin = Some(input.into_bytes());
            let command = self.command(
                "git",
                &["cat-file", "--batch-check=%(objecttype) %(objectname)"],
            );
            let ran = self.run_with(command, "git", options, Logged::Output)?;
            let answered = String::from_utf8_lossy(&ran.stdout);
            // One line for each name, in order; another shape leaves a name to `get`.
            for (name, line) in names.iter().zip(answered.lines()) {
                if let Some(commit) = line.strip_prefix("commit ").filter(|id| is_object_id(id)) {
                    found.insert((*name).to_owned(), commit.to_owned());
                }
            }
        }
        Ok(Commits { repo: self, found })
    }

    /// Whether `older` is an ancestor of `newer`, or the same commit.
    pub fn ancestor(&self, older: &str, newer: &str) -> Result<bool> {
        let arguments = ["merge-base", "--is-ancestor", older, newer];
        match self.run("git", &arguments, TIMEOUT)?.code {
            0 => Ok(true),
            1 => Ok(false),
            code => Err(Error::Refused(failed("git", &arguments, code))),
        }
    }

    /// The committed text of `path` at `sha`, which must be an ordinary file there.
    pub fn source(&self, sha: &str, path: &str) -> Result<String> {
        let listed = self.git(&["ls-tree", sha, "--", path])?;
        let mode = listed.split(' ').next().unwrap_or_default();
        if !matches!(mode, "100644" | "100755") {
            return Err(Error::Refused(format!(
                "release input must be an ordinary committed file: {path}"
            )));
        }
        self.call("git", &["show", &format!("{sha}:{path}")])
    }
}

/// A command that exited with `code`, named by its program and Git's subcommand only,
/// and where its output is.
fn failed(program: &str, arguments: &[&str], code: i64) -> String {
    match arguments.first().filter(|_| program == "git") {
        Some(subcommand) => format!("git {subcommand} {}", exited(code)),
        None => format!("{program} {}", exited(code)),
    }
}

/// How a failed command ended, pointing to the release log that holds its output.
pub fn exited(code: i64) -> String {
    format!("exited {code}; see the release log")
}

/// The environment of every child a release runs, and a project command's temporary
/// directory when it has one.
pub fn child_environment(command: &mut Command, temporary: Option<&Path>) {
    command
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GH_HOST", "github.com")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1");
    if let Some(temporary) = temporary {
        for key in [
            "TMP",
            "TEMP",
            "TMPDIR",
            "XDG_CACHE_HOME",
            "XDG_STATE_HOME",
            "XDG_DATA_HOME",
        ] {
            command.env(key, temporary);
        }
        command.env("PYTHONDONTWRITEBYTECODE", "1");
    }
}

/// What the release log records of the child `program` that ended as `ran`: a line
/// naming the program and its exit, never its arguments, then its standard output and
/// standard error as `logged` says, each URL in them without its user information.
fn record(program: &str, ran: &Ran, logged: Logged) -> Vec<u8> {
    let mut record = format!("\n[{program} exit={}]\n", ran.code).into_bytes();
    if logged == Logged::Output {
        record.extend(without_url_credentials(&ran.stdout));
        record.extend(without_url_credentials(&ran.stderr));
    }
    record
}

/// Append `bytes` to the log at `path`, after a newline when the log does not end on
/// one and `own_line` asks for it.
pub fn append_to(path: &Path, bytes: &[u8], own_line: bool) -> std::io::Result<()> {
    let path = storage::checked(path).map_err(|fault| std::io::Error::other(fault.to_string()))?;
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(path)?;
    if own_line {
        let end = file.seek(SeekFrom::End(0))?;
        if end > 0 {
            file.seek(SeekFrom::Start(end - 1))?;
            let mut last = [0u8; 1];
            file.read_exact(&mut last)?;
            if last[0] != b'\n' {
                file.write_all(b"\n")?;
            }
        }
    }
    file.write_all(bytes)
}

/// `output` with the user information of each URL in it, which can carry a token,
/// replaced by `***`: a scheme, `://`, then an authority up to `/`, `?`, `#`, a space or
/// a quote, its user information everything before its last `@`. An address such as
/// `git@host:path` carries no password and stays as it is.
pub fn without_url_credentials(output: &[u8]) -> Vec<u8> {
    let scheme_byte = |byte: u8| byte.is_ascii_alphanumeric() || b"+.-".contains(&byte);
    let ends_authority =
        |byte: u8| byte.is_ascii_whitespace() || b"/?#\"'`<>()[]{},;".contains(&byte);
    let mut kept = Vec::with_capacity(output.len());
    let mut position = 0;
    while let Some(found) = output[position..]
        .windows(3)
        .position(|window| window == b"://")
        .map(|offset| position + offset)
    {
        let mut start = found;
        while start > position && scheme_byte(output[start - 1]) {
            start -= 1;
        }
        // A scheme starts with a letter.
        while start < found && !output[start].is_ascii_alphabetic() {
            start += 1;
        }
        let authority = found + 3;
        let end = output[authority..]
            .iter()
            .position(|&byte| ends_authority(byte))
            .map_or(output.len(), |offset| authority + offset);
        match output[authority..end]
            .iter()
            .rposition(|&byte| byte == b'@')
        {
            Some(at) if start < found => {
                kept.extend_from_slice(&output[position..authority]);
                kept.extend_from_slice(b"***");
                position = authority + at;
            }
            _ => {
                kept.extend_from_slice(&output[position..authority]);
                position = authority;
            }
        }
    }
    kept.extend_from_slice(&output[position..]);
    kept
}

fn invalid_remote_ref() -> Error {
    Error::Refused("invalid or duplicate remote Git reference".into())
}

/// `url` with its user information, which can carry a token, replaced by `***`:
/// `^((?:[A-Za-z][A-Za-z0-9+.-]*://)?)[^/]*@` with `***@` after the scheme.
fn without_credentials(url: &str) -> String {
    let scheme = url
        .find("://")
        .filter(|&end| {
            let name = &url[..end];
            name.starts_with(|first: char| first.is_ascii_alphabetic())
                && name
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || "+.-".contains(character))
        })
        .map(|end| end + 3);
    // The scheme is optional: without user information after it, the whole URL is
    // read again from its start.
    for prefix in scheme.into_iter().chain([0]) {
        let rest = &url[prefix..];
        let authority = &rest[..rest.find('/').unwrap_or(rest.len())];
        if let Some(at) = authority.rfind('@') {
            return format!("{}***@{}", &url[..prefix], &rest[at + 1..]);
        }
    }
    url.to_owned()
}

/// A full SHA-1 or SHA-256 object name in lowercase.
pub fn is_object_id(text: &str) -> bool {
    matches!(text.len(), 40 | 64)
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// `path` with every link resolved, or as it is when it cannot be: the same checkout
/// compares equal however it is spelled.
fn resolved(path: &Path) -> PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// The `OWNER/REPO` a GitHub remote URL names: `https://github.com/`, `git@github.com:`
/// or `ssh://git@github.com/`, then one owner and one repository, `.git` dropped.
pub(super) fn github_repository(url: &str) -> Option<&str> {
    let rest = [
        "https://github.com/",
        "git@github.com:",
        "ssh://git@github.com/",
    ]
    .iter()
    .find_map(|prefix| url.strip_prefix(prefix))?;
    let (owner, repository) = rest.split_once('/')?;
    // `([^/]+/[^/]+?)(?:\.git)?` takes the shortest repository the rest allows.
    let repository = repository
        .strip_suffix(".git")
        .filter(|name| !name.is_empty())
        .unwrap_or(repository);
    let valid = |part: &str| !part.is_empty() && !part.contains('/');
    (valid(owner) && valid(repository)).then(|| &rest[..owner.len() + 1 + repository.len()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_github_remote_names_its_repository() {
        for (url, named) in [
            (
                "https://github.com/someone/project.git",
                Some("someone/project"),
            ),
            (
                "https://github.com/someone/project",
                Some("someone/project"),
            ),
            (
                "git@github.com:someone/project.git",
                Some("someone/project"),
            ),
            (
                "ssh://git@github.com/someone/project",
                Some("someone/project"),
            ),
            ("https://github.com/someone/.git", Some("someone/.git")),
            (
                "https://github.com/someone/project.git.git",
                Some("someone/project.git"),
            ),
            ("https://github.com/someone/project/extra", None),
            ("https://github.com/someone", None),
            ("https://example.invalid/someone/project", None),
            ("http://github.com/someone/project", None),
        ] {
            assert_eq!(github_repository(url), named, "{url}");
        }
    }

    #[test]
    fn a_remote_url_is_shown_without_its_user_information() {
        let token = format!(
            "https://user:{}@github.com/someone/project.git",
            "x".repeat(8)
        );
        for (url, shown) in [
            (token.as_str(), "https://***@github.com/someone/project.git"),
            ("ssh://git@example.invalid/x", "ssh://***@example.invalid/x"),
            (
                "git@example.invalid:someone/project",
                "***@example.invalid:someone/project",
            ),
            (
                "https://github.com/someone/project",
                "https://github.com/someone/project",
            ),
            ("https://github.com/a@b", "https://github.com/a@b"),
        ] {
            assert_eq!(without_credentials(url), shown, "{url}");
        }
    }

    #[test]
    fn a_child_is_logged_by_its_program_and_output_without_credentials() {
        let token = "x".repeat(8);
        let ran = Ran {
            code: 1,
            stdout: format!(
                "https://user:{token}@github.com/someone/project.git\ngit@example.invalid:a/b\n"
            )
            .into_bytes(),
            stderr: format!(
                "fatal: unable to access 'https://{token}@github.com/someone/': denied\n\
                 see https://docs.github.com/a@b and ssh://git@example.invalid/x\n"
            )
            .into_bytes(),
        };
        let logged = String::from_utf8(record("gh", &ran, Logged::Output)).expect("UTF-8");
        assert_eq!(
            logged,
            "\n[gh exit=1]\nhttps://***@github.com/someone/project.git\n\
             git@example.invalid:a/b\nfatal: unable to access 'https://***@github.com/someone/': \
             denied\nsee https://docs.github.com/a@b and ssh://***@example.invalid/x\n"
        );
        assert!(!logged.contains(&token));
        // A download's bytes are a file, not a message: only its exit is kept.
        assert_eq!(record("gh", &ran, Logged::ExitOnly), b"\n[gh exit=1]\n");
        // Output that is not UTF-8 is kept as it is.
        let binary = Ran {
            code: 0,
            stdout: vec![0xff, b'a', b':', b'/', b'/'],
            stderr: Vec::new(),
        };
        assert_eq!(
            record("git", &binary, Logged::Output),
            b"\n[git exit=0]\n\xffa://"
        );
    }

    #[test]
    fn a_failed_command_appends_its_exit_to_the_release_log_and_never_its_arguments() {
        let directory = tempfile::tempdir().expect("scratch");
        let root = dunce::canonicalize(directory.path()).expect("root");
        let cancel = Cancel::new();
        let repo = Repo::new(root.clone(), &cancel);
        let log = root.join("run.log");
        repo.set_log(Some(log.clone()));
        // An absent key: Git exits 1 and prints nothing.
        let secret = format!("relkit.argument-{}", "s".repeat(8));
        let refusal = repo
            .call(
                "git",
                &["config", "--file", "absent.config", "--get", &secret],
            )
            .expect_err("refused");
        assert_eq!(
            refusal.to_string(),
            "git config exited 1; see the release log"
        );
        let logged = std::fs::read_to_string(&log).expect("log");
        assert_eq!(logged, "\n[git exit=1]\n");
        repo.set_log(None);
        repo.git(&["--version"]).expect("git");
        assert_eq!(std::fs::read_to_string(&log).expect("log"), logged);
    }

    #[test]
    fn names_are_resolved_to_commits_in_one_process_and_what_is_none_is_refused() {
        let directory = tempfile::tempdir().expect("scratch");
        let root = dunce::canonicalize(directory.path()).expect("root");
        let cancel = Cancel::new();
        let repo = Repo::new(root.clone(), &cancel);
        repo.git(&["init", "-q"]).expect("init");
        let mut commits = Vec::new();
        for subject in ["first", "second", "third"] {
            repo.git(&[
                "-c",
                "user.name=Example",
                "-c",
                "user.email=dev@example.invalid",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                subject,
            ])
            .expect("commit");
            commits.push(repo.git(&["rev-parse", "HEAD"]).expect("commit"));
        }
        let tree = repo.git(&["rev-parse", "HEAD^{tree}"]).expect("tree");
        let missing = "1".repeat(40);
        let upper = commits[2].to_ascii_uppercase();
        let log = root.join("run.log");
        repo.set_log(Some(log.clone()));

        // The names between the commits answer for none and shift no other's answer.
        let names = [&commits[0], &missing, &commits[1][..10], &tree, &upper];
        let found = repo.commits(names).expect("resolved");

        assert_eq!(found.get(&commits[0]).expect("full"), commits[0]);
        assert_eq!(found.get(&commits[1][..10]).expect("short"), commits[1]);
        assert_eq!(found.get(&upper).expect("upper case"), commits[2]);
        let logged = std::fs::read_to_string(&log).expect("log");
        assert_eq!(logged.matches("[git exit=").count(), 1, "{logged}");
        for name in [&missing, &tree] {
            let refusal = found.get(name).expect_err("no commit");
            assert_eq!(
                refusal.to_string(),
                "git rev-parse exited 128; see the release log"
            );
        }
    }

    #[test]
    fn a_tag_name_with_a_unicode_line_separator_is_one_tag() {
        let directory = tempfile::tempdir().expect("scratch");
        let root = dunce::canonicalize(directory.path()).expect("root");
        let cancel = Cancel::new();
        let repo = Repo::new(root, &cancel);
        let person = [
            "-c",
            "user.name=Example",
            "-c",
            "user.email=dev@example.invalid",
        ];
        repo.git(&["init", "-q"]).expect("init");
        let commit = [
            &person[..],
            &["commit", "-q", "--allow-empty", "-m", "first"],
        ]
        .concat();
        repo.git(&commit).expect("commit");
        let commit = repo.git(&["rev-parse", "HEAD"]).expect("commit");
        let name = "nightly\u{2028}build";
        repo.git(&["tag", name]).expect("tag");
        let expected = BTreeMap::from([(format!("refs/tags/{name}"), commit.clone())]);
        assert_eq!(repo.local_tags().expect("tags"), expected);
        assert_eq!(repo.tag_commits().expect("tags"), expected);
        assert_eq!(
            repo.remote_refs(".")
                .expect("refs")
                .get(&format!("refs/tags/{name}")),
            Some(&commit)
        );
        assert!(
            repo.merged_tags(&commit)
                .expect("tags")
                .contains(&format!("refs/tags/{name}"))
        );
    }

    #[test]
    fn only_a_full_lowercase_object_name_is_one() {
        assert!(is_object_id(&"a".repeat(40)) && is_object_id(&"0".repeat(64)));
        assert!(!is_object_id(&"A".repeat(40)) && !is_object_id(&"a".repeat(41)));
    }
}
