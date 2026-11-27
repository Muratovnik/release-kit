//! Unit tests of the native guard. The expected hook bytes are the literal files of
//! `crates/conformance/guards/`, written from the design of the native guard, not from
//! the constants here.

use std::path::PathBuf;

use super::*;
use crate::config;
use crate::git;
use crate::process::Cancel;

const LITERAL_PRE_PUSH: &str = include_str!("../../../../conformance/guards/native-pre-push");
const LITERAL_COMMIT_MSG: &str = include_str!("../../../../conformance/guards/native-commit-msg");
const SH_WRAPPER: &str = include_str!("../../wrappers/relkit.sh");

const PIN_TEXT: &str = "format 1\nversion 1.0.0\nurl https://example.invalid/download\n\
                        asset x86_64-unknown-linux-gnu relkit-x86_64-unknown-linux-gnu.tar.gz \
                        10 0000000000000000000000000000000000000000000000000000000000000000\n";

struct Repository {
    _directory: tempfile::TempDir,
    root: PathBuf,
}

impl Repository {
    /// A repository on the pin layout whose native guard is installed and records the
    /// tree's current inputs, without a secret policy.
    fn new() -> Repository {
        let directory = tempfile::tempdir().expect("directory");
        let root = dunce::canonicalize(directory.path())
            .expect("canonical")
            .join("repository");
        std::fs::create_dir(&root).expect("repository");
        let output = git::run(&root, &["init", "-q"], None, &Cancel::new()).expect("git");
        assert!(output.success());
        let repository = Repository {
            _directory: directory,
            root,
        };
        repository.write("relkit.toml", b"[exposure]\n");
        repository.write(pin::PIN_PATH, PIN_TEXT.as_bytes());
        repository.write(SH_WRAPPER_PATH, SH_WRAPPER.as_bytes());
        repository.write(PS1_WRAPPER_PATH, b"# the PowerShell wrapper\n");
        repository.hook("pre-push", PRE_PUSH);
        repository.hook("commit-msg", COMMIT_MSG);
        let guard = repository.guard();
        std::fs::create_dir_all(&guard).expect("guard directory");
        std::fs::write(guard.join(WRAPPER), SH_WRAPPER).expect("wrapper copy");
        std::fs::write(guard.join(PIN), PIN_TEXT).expect("pin copy");
        repository.record(&repository.accepting_the_tree());
        repository
    }

    fn write(&self, relative: &str, bytes: &[u8]) {
        let path = repository_path(&self.root, relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("directories");
        std::fs::write(path, bytes).expect("write");
    }

    fn digest(&self, relative: &str) -> String {
        hex_digest(&std::fs::read(repository_path(&self.root, relative)).expect("input"))
    }

    fn hook(&self, name: &str, text: &str) {
        let path = self.root.join(".git").join("hooks").join(name);
        std::fs::create_dir_all(path.parent().expect("hooks")).expect("hooks");
        std::fs::write(&path, text).expect("hook");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("mode");
        }
    }

    fn guard(&self) -> PathBuf {
        self.root.join(".git").join("hooks").join(DIRECTORY)
    }

    /// The `[accepted]` lines of a record that accepts exactly the tree's inputs now.
    fn accepting_the_tree(&self) -> String {
        let mut lines = vec![
            format!("\"relkit.toml\" = [\"{}\"]", self.digest("relkit.toml")),
            "\".betterleaks.toml\" = [\"absent\"]".to_owned(),
        ];
        for relative in [pin::PIN_PATH, SH_WRAPPER_PATH, PS1_WRAPPER_PATH] {
            lines.push(format!("\"{relative}\" = [\"{}\"]", self.digest(relative)));
        }
        lines.join("\n")
    }

    /// Write `guard.toml` with the copies' digests and these `[accepted]` lines.
    fn record(&self, accepted: &str) {
        let guard = self.guard();
        let digest = |name: &str| hex_digest(&std::fs::read(guard.join(name)).expect("copy"));
        let text = format!(
            "format = 1\ntemplate = 1\nwrapper = \"{}\"\npin = \"{}\"\n\n[accepted]\n{accepted}\n",
            digest(WRAPPER),
            digest(PIN)
        );
        std::fs::write(guard.join(RECORD), text).expect("record");
    }

    fn config(&self) -> Config {
        config::load(&self.root).expect("relkit.toml")
    }

    fn problem(&self) -> Option<String> {
        super::super::problem(&self.root, Ok(&self.config()))
    }

    fn check(&self) -> super::super::Checked {
        super::super::check(&self.root, Ok(&self.config()), true, false)
    }
}

fn assert_ascii_lf(name: &str, text: &str) {
    assert!(text.is_ascii(), "{name} is not ASCII");
    assert!(!text.contains('\r'), "{name} has a carriage return");
    assert!(text.ends_with('\n'), "{name} does not end its last line");
}

#[test]
fn the_hooks_are_the_literal_bodies_and_keep_the_marker_lines() {
    assert_eq!(PRE_PUSH, LITERAL_PRE_PUSH);
    assert_eq!(COMMIT_MSG, LITERAL_COMMIT_MSG);
    // The Python implementation replaces a hook carrying these lines and refuses one
    // without them, so it can still reinstall over the native guard.
    assert_eq!(PRE_PUSH.lines().nth(1), Some(super::super::MARKER));
    assert_eq!(COMMIT_MSG.lines().nth(1), Some(COMMIT_MARKER));
    for (name, text) in [
        ("pre-push", PRE_PUSH),
        ("commit-msg", COMMIT_MSG),
        ("the sh wrapper", SH_WRAPPER),
    ] {
        assert_ascii_lf(name, text);
    }
}

#[test]
fn an_intact_native_guard_passes_both_checks() {
    let repository = Repository::new();
    assert_eq!(repository.problem(), None);
    let checked = repository.check();
    assert_eq!((checked.failure, checked.commit_warning), (None, None));
}

#[test]
fn only_a_tree_with_the_pin_is_judged_by_the_native_guard() {
    let repository = Repository::new();
    assert_eq!(applies(&repository.root), Ok(true));
    std::fs::remove_file(repository.root.join(".github/relkit.pin")).expect("remove");
    assert_eq!(applies(&repository.root), Ok(false));
    repository.write(".github/relkit.pyz", b"projection");
    assert_eq!(applies(&repository.root), Ok(false));
    // Without a pin the zipapp guard judges, and the native hooks are no template of it.
    let problem = repository
        .problem()
        .expect("the zipapp guard refuses the native hook");
    assert!(problem.contains("is not an intact supported release-kit guard template"));
}

#[test]
fn each_input_outside_its_reviewed_set_is_named() {
    for relative in [
        "relkit.toml",
        pin::PIN_PATH,
        SH_WRAPPER_PATH,
        PS1_WRAPPER_PATH,
    ] {
        let repository = Repository::new();
        let before = repository.digest(relative);
        let mut bytes = std::fs::read(repository_path(&repository.root, relative)).unwrap();
        bytes.extend_from_slice(b"# changed\n");
        repository.write(relative, &bytes);
        let after = repository.digest(relative);
        let problem = repository.problem().expect("a changed input refuses");
        assert!(
            problem.contains(&format!(
                "\n  {relative}: current {after} is not among the 1 reviewed\n"
            )),
            "{relative}: {problem}"
        );
        assert!(problem.starts_with("owner pre-push guard has drifted: "));
        assert!(!problem.contains(&before), "{problem}");
        // Exactly one input is named.
        assert_eq!(problem.matches(": current ").count(), 1, "{problem}");
        let checked = repository.check();
        assert_eq!(checked.failure.as_deref(), Some(problem.as_str()));
    }
}

#[test]
fn a_digest_any_reviewed_worktree_carried_is_accepted() {
    let repository = Repository::new();
    let first = repository.digest(pin::PIN_PATH);
    repository.write(
        pin::PIN_PATH,
        format!("{PIN_TEXT}# other worktree\n").as_bytes(),
    );
    let second = repository.digest(pin::PIN_PATH);
    let accepted = repository.accepting_the_tree().replace(
        &format!("[\"{second}\"]"),
        &format!("[\"{first}\", \"{second}\"]"),
    );
    repository.record(&accepted);
    assert_eq!(repository.problem(), None);
    // The other digest of the set is accepted too, but nothing outside it.
    repository.write(pin::PIN_PATH, PIN_TEXT.as_bytes());
    assert_eq!(repository.problem(), None);
    repository.write(pin::PIN_PATH, format!("{PIN_TEXT}# third\n").as_bytes());
    let problem = repository.problem().expect("outside the set");
    assert!(
        problem.contains(".github/relkit.pin: current "),
        "{problem}"
    );
    assert!(problem.contains("is not among the 2 reviewed"), "{problem}");
}

#[test]
fn only_the_optional_secret_policy_may_be_absent() {
    let repository = Repository::new();
    // Absent and recorded as absent: accepted.
    assert_eq!(repository.problem(), None);
    // Present now, so its digest is not in the set.
    repository.write(".betterleaks.toml", b"title = \"x\"\n");
    let problem = repository.problem().expect("present secret policy");
    assert!(problem.contains(".betterleaks.toml: current "), "{problem}");
    // A required input that is not found is named as missing, not taken as absent.
    let repository = Repository::new();
    std::fs::remove_file(repository_path(&repository.root, PS1_WRAPPER_PATH)).unwrap();
    let problem = repository.problem().expect("missing wrapper");
    assert!(
        problem.contains("\n  .github/relkit.ps1: missing from the tree\n"),
        "{problem}"
    );
}

#[test]
fn an_input_that_cannot_be_examined_is_refused_not_absent() {
    let repository = Repository::new();
    // A directory where the optional secret policy would be: any answer but "not
    // found" refuses, with the input's name and the error.
    std::fs::create_dir(repository.root.join(".betterleaks.toml")).unwrap();
    let problem = repository.problem().expect("unreadable input");
    assert!(
        problem.contains("\n  .betterleaks.toml: cannot be examined: "),
        "{problem}"
    );
}

#[test]
fn a_changed_copy_in_the_guard_directory_has_drifted() {
    for name in [WRAPPER, PIN] {
        let repository = Repository::new();
        let copy = repository.guard().join(name);
        let mut bytes = std::fs::read(&copy).unwrap();
        bytes.extend_from_slice(b"# changed\n");
        std::fs::write(&copy, bytes).unwrap();
        let problem = repository.problem().expect("drifted copy");
        assert!(
            problem.starts_with("owner pre-push guard copy has drifted: "),
            "{problem}"
        );
        assert!(problem.contains(&copy.display().to_string()), "{problem}");
        let warning = repository.check().commit_warning.expect("commit warning");
        assert!(warning.starts_with("owner commit guard copy has drifted: "));
    }
}

#[test]
fn a_hook_that_is_not_the_native_body_has_drifted() {
    let repository = Repository::new();
    let mut text = PRE_PUSH.to_owned();
    text.push_str("exit 0\n");
    repository.hook("pre-push", &text);
    let problem = repository.problem().expect("drifted hook");
    assert!(problem.starts_with("owner pre-push guard has drifted: "));
    assert!(problem.contains("is not the native release-kit guard"));
    // Line endings are part of the body: sh would read a carriage return into "$1".
    repository.hook("pre-push", &PRE_PUSH.replace('\n', "\r\n"));
    assert!(repository.problem().is_some());
    repository.hook("commit-msg", &COMMIT_MSG.replace("--owner", "--owner "));
    let warning = repository.check().commit_warning.expect("commit warning");
    assert!(warning.starts_with("owner commit guard has drifted: "));
}

#[test]
fn a_missing_hook_or_record_names_what_to_install() {
    let repository = Repository::new();
    std::fs::remove_file(repository.guard().join(RECORD)).unwrap();
    let problem = repository.problem().expect("no record");
    assert!(problem.starts_with("owner pre-push guard has no record at "));
    std::fs::remove_file(repository.root.join(".git/hooks/pre-push")).unwrap();
    let problem = repository.problem().expect("no hook");
    assert!(problem.starts_with("owner pre-push guard is not installed at "));
}

#[test]
fn a_record_is_read_as_format_1_only() {
    let digest = "a".repeat(64);
    let valid = format!(
        "format = 1\ntemplate = 1\nwrapper = \"{digest}\"\npin = \"{digest}\"\n\n\
         [accepted]\n\"relkit.toml\" = [\"{digest}\"]\n\".betterleaks.toml\" = [\"absent\"]\n\n\
         [legacy]\n\".github/relkit.pyz\" = [\"{digest}\"]\n"
    );
    assert!(parse(valid.as_bytes()).is_ok());
    for (change, reason) in [
        (("format = 1", "format = 2"), "format 2 is not format 1"),
        (
            ("template = 1", "template = 3"),
            "template 3 is not template 1",
        ),
        (
            ("wrapper = \"a", "wrapper = \"A"),
            "wrapper is not a SHA-256 digest",
        ),
        (
            ("[\"absent\"]", "[\"\"]"),
            "the set of .betterleaks.toml holds \"\"",
        ),
        (("[legacy]", "[other]"), "unknown field `other`"),
    ] {
        let text = valid.replacen(change.0, change.1, 1);
        let error = parse(text.as_bytes()).expect_err(change.1);
        assert!(error.contains(reason), "{change:?}: {error}");
    }
}

#[test]
fn the_guarded_inputs_replace_the_zipapp_with_the_pin_and_both_wrappers() {
    let repository = Repository::new();
    assert_eq!(
        guarded_inputs(&repository.config()),
        [
            "relkit.toml",
            ".betterleaks.toml",
            ".github/relkit.pin",
            ".github/relkit",
            ".github/relkit.ps1",
        ]
    );
}
