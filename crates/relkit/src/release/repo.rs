//! The repository a release is coordinated in, read through Git: that it is a complete,
//! project-local checkout, the identity of its remote, the remote's refs and its own
//! tags (`release/backend.py`).
//!
//! Every child runs in the root with optional locks and replace objects off, for at most
//! its timeout. Its arguments and environment are never part of a message: they may
//! carry a credential.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::{Error, Result};
use crate::process::{self, Cancel, Options, RunError};
use crate::text::pystr;

/// How long one Git or `gh` command may take.
pub const TIMEOUT: Duration = Duration::from_secs(120);

/// A child that ran to its end.
pub struct Ran {
    pub code: i64,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// The checkout at `root`, its spelling already the release root's.
pub struct Repo<'a> {
    pub root: PathBuf,
    pub cancel: &'a Cancel,
}

impl Repo<'_> {
    /// Run `program` with `arguments` in the root and return how it ended; a timeout is
    /// pending work, as the reference reports it, and an interruption stops the command.
    pub fn run(&self, program: &str, arguments: &[&str], timeout: Duration) -> Result<Ran> {
        let mut command = Command::new(program);
        command
            .args(arguments)
            .current_dir(&self.root)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GH_HOST", "github.com")
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1");
        match process::run(command, Options::capture(timeout, self.cancel)) {
            Ok(finished) => Ok(Ran {
                code: finished.returncode(),
                stdout: finished.stdout,
                stderr: finished.stderr,
            }),
            Err(RunError::TimedOut) => Err(Error::Pending(format!(
                "{program} timed out after {}s; if it changed remote state, reconcile with \
                 `relkit release resume VERSION --publish`",
                timeout.as_secs()
            ))),
            Err(RunError::Spawn(error) | RunError::Io(error)) => {
                Err(Error::Refused(format!("cannot execute {program}: {error}")))
            }
            Err(RunError::Interrupted) => Err(Error::interrupted()),
            Err(RunError::CleanupUnconfirmed(message)) => Err(Error::CleanupUnconfirmed(message)),
        }
    }

    /// The standard output of a command that must succeed, as UTF-8.
    pub fn call(&self, program: &str, arguments: &[&str]) -> Result<String> {
        let ran = self.run(program, arguments, TIMEOUT)?;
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
                "complete Git history is required but {} is a shallow clone; run `git fetch \
                 --unshallow` there, then plan again",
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
        for line in pystr::splitlines(&self.git(&["ls-remote", "--tags", "--heads", remote])?) {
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
        Ok(pystr::splitlines(&listed)
            .into_iter()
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
        for line in pystr::splitlines(&listed) {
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
        Ok(pystr::splitlines(&listed)
            .into_iter()
            .map(str::to_owned)
            .collect())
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

/// A command that exited with `code`, named by its program and subcommand only.
fn failed(program: &str, arguments: &[&str], code: i64) -> String {
    match arguments.first().filter(|_| program == "git") {
        Some(subcommand) => format!("git {subcommand} exited {code}"),
        None => format!("{program} exited {code}"),
    }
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
fn github_repository(url: &str) -> Option<&str> {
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
    fn only_a_full_lowercase_object_name_is_one() {
        assert!(is_object_id(&"a".repeat(40)) && is_object_id(&"0".repeat(64)));
        assert!(!is_object_id(&"A".repeat(40)) && !is_object_id(&"a".repeat(41)));
    }
}
