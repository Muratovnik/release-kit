//! Unit tests of the native guard's installation: the choice of the pin the guard's copy
//! reads, a plan that writes nothing, an installation the guard check accepts, and a
//! second installation that writes nothing.

use std::path::{Path, PathBuf};

use super::*;
use crate::config;
use crate::git;
use crate::guard;
use crate::process::Cancel;

const ZERO: &str = "0000000000000000000000000000000000000000000000000000000000000000";

/// A pin of `version` naming a build for this system, as the guard's copy needs one.
fn pin_text(version: &str) -> String {
    let (target, _) = Host::current().targets();
    let extension = if cfg!(windows) { "zip" } else { "tar.gz" };
    format!(
        "format 1\nversion {version}\nurl https://example.invalid/v{version}\n\
         asset {target} relkit-{target}.{extension} 10 {ZERO}\n"
    )
}

struct Repository {
    _directory: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
}

impl Repository {
    /// A repository on the pin layout with one commit, its pin at `version`, its hooks
    /// where Git runs them whatever this machine's global configuration says.
    fn new(version: &str) -> Repository {
        let directory = tempfile::tempdir().expect("directory");
        let base = dunce::canonicalize(directory.path()).expect("canonical");
        let root = base.join("main");
        std::fs::create_dir(&root).expect("repository");
        let repository = Repository {
            _directory: directory,
            base,
            root,
        };
        repository.git(&["init", "-q", "-b", "main"]);
        let hooks = repository.root.join(".git").join("hooks");
        repository.git(&["config", "core.hooksPath", &hooks.to_string_lossy()]);
        repository.write(&repository.root, "relkit.toml", "[exposure]\n");
        repository.write(&repository.root, pin::PIN_PATH, &pin_text(version));
        for wrapper in wrappers::ALL {
            repository.write(&repository.root, wrapper.path, wrapper.text);
        }
        repository.git(&["add", "-A"]);
        repository.git(&[
            "-c",
            "user.name=Example",
            "-c",
            "user.email=example@example.invalid",
            "commit",
            "-q",
            "-m",
            "build: run relkit from the pin",
        ]);
        repository
    }

    fn git(&self, arguments: &[&str]) {
        let output = git::run(&self.root, arguments, None, &Cancel::new()).expect("git");
        assert!(
            output.success(),
            "git {arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn write(&self, tree: &Path, relative: &str, text: &str) {
        let path = repository_path(tree, relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("directories");
        std::fs::write(path, text).expect("write");
    }

    /// A linked worktree `name` beside the main one whose pin is at `version`.
    fn linked(&self, name: &str, version: &str) -> PathBuf {
        let path = self.base.join(name);
        self.git(&["worktree", "add", "-q", "-b", name, &path.to_string_lossy()]);
        self.write(&path, pin::PIN_PATH, &pin_text(version));
        path
    }

    fn hooks(&self) -> PathBuf {
        self.root.join(".git").join("hooks")
    }

    fn guard(&self) -> PathBuf {
        self.hooks().join(native::DIRECTORY)
    }

    fn plan(&self) -> Plan {
        plan(&self.root, &Cancel::new()).expect("plan")
    }

    fn install(&self) -> Vec<PathBuf> {
        apply(&self.plan(), &Cancel::new()).expect("install")
    }

    /// Every file below the repository's Git directory and the tree, with its bytes.
    fn snapshot(&self) -> Vec<(PathBuf, Vec<u8>)> {
        fn walk(directory: &Path, found: &mut Vec<(PathBuf, Vec<u8>)>) {
            let mut entries: Vec<_> = std::fs::read_dir(directory)
                .expect("directory")
                .flatten()
                .collect();
            entries.sort_by_key(std::fs::DirEntry::path);
            for entry in entries {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, found);
                } else {
                    found.push((path.clone(), std::fs::read(&path).expect("file")));
                }
            }
        }
        let mut found = Vec::new();
        walk(&self.root, &mut found);
        // Git refreshes its index when asked about the tree; that is not a write of ours.
        found.retain(|(path, _)| path.file_name().is_some_and(|name| name != "index"));
        found
    }
}

fn candidate(source: &str, version: &str) -> Candidate {
    let text = pin_text(version);
    Candidate {
        source: PathBuf::from(source),
        pin: pin::parse(text.as_bytes()).expect("pin"),
        bytes: text.into_bytes(),
    }
}

#[test]
fn the_newest_version_wins_and_the_first_named_wins_a_tie() {
    let chosen = |candidates: Vec<Candidate>| newest(candidates).map(|found| found.source);
    assert_eq!(
        chosen(vec![
            candidate("installed", "1.0.0"),
            candidate("tree", "1.2.0"),
            candidate("other", "1.10.0"),
        ]),
        Some(PathBuf::from("other"))
    );
    // The installed copy is never moved to an older version.
    assert_eq!(
        chosen(vec![
            candidate("installed", "2.0.0"),
            candidate("tree", "1.9.9")
        ]),
        Some(PathBuf::from("installed"))
    );
    // Equal versions keep the first: the installed copy, then the tree.
    assert_eq!(
        chosen(vec![
            candidate("installed", "1.0.0"),
            candidate("tree", "1.0.0")
        ]),
        Some(PathBuf::from("installed"))
    );
    // A release is newer than its prerelease, and SemVer beats what is not SemVer.
    assert_eq!(
        chosen(vec![
            candidate("tree", "1.0.0-rc.1"),
            candidate("other", "1.0.0")
        ]),
        Some(PathBuf::from("other"))
    );
    assert_eq!(
        chosen(vec![
            candidate("tree", "nightly"),
            candidate("other", "0.0.1")
        ]),
        Some(PathBuf::from("other"))
    );
    assert_eq!(chosen(Vec::new()), None);
}

#[test]
fn the_copy_takes_the_newest_pin_among_the_live_worktrees() {
    let repository = Repository::new("1.0.0");
    let newer = repository.linked("newer", "2.0.0");
    repository.linked("older", "0.9.0");
    let plan = repository.plan();
    assert_eq!(plan.pin.version, "2.0.0");
    assert_eq!(plan.pin.source, repository_path(&newer, pin::PIN_PATH));
    assert_eq!(plan.pin.bytes, pin_text("2.0.0").into_bytes());
    // Every worktree's pin is still accepted.
    let accepted = plan.json["guard"]["sets"]["accepted"][pin::PIN_PATH]
        .as_array()
        .expect("the pin's set")
        .len();
    assert_eq!(accepted, 3);
}

#[test]
fn an_installed_copy_is_never_moved_to_an_older_pin() {
    let repository = Repository::new("1.0.0");
    repository.install();
    // A newer tree pin moves the copy forward.
    repository.write(&repository.root, pin::PIN_PATH, &pin_text("3.0.0"));
    repository.install();
    let copy = repository.guard().join(native::PIN);
    assert_eq!(
        std::fs::read_to_string(&copy).expect("copy"),
        pin_text("3.0.0")
    );
    // Back to an older one, the copy stays, and the tree's pin is accepted.
    repository.write(&repository.root, pin::PIN_PATH, &pin_text("2.0.0"));
    let plan = repository.plan();
    assert_eq!(plan.pin.source, copy);
    assert_eq!(plan.pin.version, "3.0.0");
    apply(&plan, &Cancel::new()).expect("install");
    assert_eq!(
        std::fs::read_to_string(&copy).expect("copy"),
        pin_text("3.0.0")
    );
    let config = config::load(&repository.root).expect("config");
    assert_eq!(guard::verify(&repository.root, Ok(&config)).pre_push, None);
}

#[test]
fn a_plan_writes_nothing() {
    let repository = Repository::new("1.0.0");
    repository.linked("topic", "1.1.0");
    let before = repository.snapshot();
    let plan = repository.plan();
    assert!(!plan.writes().is_empty());
    assert_eq!(repository.snapshot(), before);
    assert!(!repository.hooks().join("pre-push").exists());
    assert!(!repository.guard().exists());
}

#[test]
fn an_installed_guard_passes_and_a_second_installation_writes_nothing() {
    let repository = Repository::new("1.0.0");
    let written = repository.install();
    let hooks = repository.hooks();
    for expected in [
        hooks.join("pre-push"),
        hooks.join("commit-msg"),
        repository.guard().join(native::WRAPPER),
        repository.guard().join(native::PIN),
        repository.guard().join(native::RECORD),
        repository.root.join(wrappers::GITATTRIBUTES),
    ] {
        assert!(written.contains(&expected), "{expected:?} in {written:?}");
    }
    assert_eq!(
        std::fs::read_to_string(hooks.join("pre-push")).expect("hook"),
        PRE_PUSH
    );
    let config = config::load(&repository.root).expect("config");
    assert_eq!(
        guard::verify(&repository.root, Ok(&config)),
        guard::Verdict::default()
    );

    let before = repository.snapshot();
    let again = repository.plan();
    assert!(again.writes().is_empty(), "{:?}", again.writes());
    assert_eq!(again.changes, Vec::new());
    assert_eq!(
        apply(&again, &Cancel::new()).expect("install"),
        Vec::<PathBuf>::new()
    );
    assert_eq!(repository.snapshot(), before);
    // The same plan, so the same fingerprint.
    assert_eq!(repository.plan().sha256, again.sha256);
}

#[test]
fn a_tree_planned_with_its_first_pin_takes_the_record_the_pinned_tree_takes() {
    // A tree on neither layout, as `relkit update --init` finds it: the policy, no pin and
    // no wrappers.
    let repository = Repository::new("1.0.0");
    let wrapper_paths: Vec<&str> = wrappers::ALL.iter().map(|wrapper| wrapper.path).collect();
    let mut removed = vec!["rm", "-q", "--", pin::PIN_PATH];
    removed.extend(&wrapper_paths);
    repository.git(&removed);
    assert_eq!(
        pin::layout(&repository.root).expect("layout"),
        Layout::Neither
    );
    let pin = pin_text("1.1.0");
    let root = &repository.root;
    let project = project(root, &root.join(".git"));

    // Without the pin it is about to get, the tree is refused, as `protect install` is.
    assert!(
        plan_with_pin(root, &Cancel::new(), None, &project)
            .expect_err("refused")
            .contains("pin relkit in it with `relkit update --init`")
    );

    let planned =
        plan_with_pin(root, &Cancel::new(), Some(pin.as_bytes()), &project).expect("planned");
    assert!(planned.skipped.is_empty(), "{:?}", planned.skipped);
    let policy = hex_digest(b"[exposure]\n");
    for (input, digest) in [
        ("relkit.toml", policy.as_str()),
        (pin::PIN_PATH, &hex_digest(pin.as_bytes())),
    ] {
        assert!(
            planned.changes.iter().any(|change| matches!(
                change,
                Change::Added { input: named, digest: added, .. }
                    if named == input && added == digest
            )),
            "{input} {digest} in {:?}",
            planned.changes
        );
    }

    // Once the update wrote the pin and the wrappers, the installation's own plan takes
    // the same record, which the update's rewrite of the guard requires.
    repository.write(root, pin::PIN_PATH, &pin);
    for wrapper in wrappers::ALL {
        repository.write(root, wrapper.path, wrapper.text);
    }
    let fresh = repository.plan();
    assert_eq!(
        fresh.json["guard"]["record"]["after_sha256"],
        planned.json["guard"]["record"]["after_sha256"]
    );
    assert!(!planned.json["guard"]["record"]["after_sha256"].is_null());
}

#[test]
fn a_file_that_changed_since_the_plan_is_not_written_over() {
    let repository = Repository::new("1.0.0");
    let plan = repository.plan();
    let hook = repository.hooks().join("pre-push");
    std::fs::create_dir_all(repository.hooks()).expect("hooks");
    std::fs::write(&hook, "#!/bin/sh\necho someone else's\n").expect("hook");
    let error = apply(&plan, &Cancel::new()).expect_err("refused");
    assert!(
        error.contains("changed while the guard was being installed"),
        "{error}"
    );
    assert_eq!(
        std::fs::read_to_string(&hook).expect("hook"),
        "#!/bin/sh\necho someone else's\n"
    );
}

#[test]
fn credentials_in_an_address_are_not_repeated() {
    // The address is put together here so that the source holds no credential in a URL.
    let (user, password) = ("user", "secret");
    assert_eq!(
        without_credentials(&format!(
            "relkit wrapper: could not download https://{user}:{password}@mirror.example.invalid/a.zip"
        )),
        "relkit wrapper: could not download https://mirror.example.invalid/a.zip"
    );
    assert_eq!(
        without_credentials("from http://127.0.0.1:8000/a and ftp://x@h"),
        "from http://127.0.0.1:8000/a and ftp://h"
    );
    assert_eq!(without_credentials("no address"), "no address");
}
