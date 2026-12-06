//! Unit tests of the native guard and of which guard judges a tree. The expected hook
//! bytes are the literal files of `crates/conformance/guards/`: the native ones written
//! from the design of the native guard, not from the constants here, and the zipapp
//! ones as the Python reference writes them.

use std::path::PathBuf;

use super::super::{Checked, MARKER, hook_content, repository_path};
use super::*;
use crate::config;
use crate::git;
use crate::process::Cancel;

const LITERAL_PRE_PUSH: &str = include_str!("../../../../conformance/guards/native-pre-push");
const LITERAL_COMMIT_MSG: &str = include_str!("../../../../conformance/guards/native-commit-msg");
const ZIPAPP_COMMIT_MSG: &str = include_str!("../../../../conformance/guards/commit-msg");
const SH_WRAPPER: &str = include_str!("../../wrappers/relkit.sh");

const PIN_TEXT: &str = "format 1\nversion 1.0.0\nurl https://example.invalid/download\n\
                        asset x86_64-unknown-linux-gnu relkit-x86_64-unknown-linux-gnu.tar.gz \
                        10 0000000000000000000000000000000000000000000000000000000000000000\n";
const ZIPAPP: &[u8] = b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";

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
        repository.write(record::SH_WRAPPER_PATH, SH_WRAPPER.as_bytes());
        repository.write(record::PS1_WRAPPER_PATH, b"# the PowerShell wrapper\n");
        repository.hook("pre-push", PRE_PUSH);
        repository.hook("commit-msg", COMMIT_MSG);
        let guard = repository.guard();
        std::fs::create_dir_all(&guard).expect("guard directory");
        std::fs::write(guard.join(WRAPPER), SH_WRAPPER).expect("wrapper copy");
        std::fs::write(guard.join(PIN), PIN_TEXT).expect("pin copy");
        repository.record(&repository.accepting_the_tree());
        repository
    }

    /// The same repository, its tree moved back to the zipapp layout: the branch from
    /// before the move, with the zipapp and without the pin and the wrappers.
    fn on_the_zipapp_layout() -> Repository {
        let repository = Repository::new();
        for relative in [
            pin::PIN_PATH,
            record::SH_WRAPPER_PATH,
            record::PS1_WRAPPER_PATH,
        ] {
            std::fs::remove_file(repository_path(&repository.root, relative)).expect("remove");
        }
        repository.write(pin::ZIPAPP_PATH, ZIPAPP);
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
        let path = self.hooks().join(name);
        std::fs::create_dir_all(path.parent().expect("hooks")).expect("hooks");
        std::fs::write(&path, text).expect("hook");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("mode");
        }
    }

    fn hooks(&self) -> PathBuf {
        self.root.join(".git").join("hooks")
    }

    fn guard(&self) -> PathBuf {
        self.hooks().join(DIRECTORY)
    }

    /// The `[accepted]` lines of a record that accepts exactly the tree's inputs now.
    fn accepting_the_tree(&self) -> String {
        let mut lines = vec![
            format!("\"relkit.toml\" = [\"{}\"]", self.digest("relkit.toml")),
            "\".betterleaks.toml\" = [\"absent\"]".to_owned(),
        ];
        for relative in [
            pin::PIN_PATH,
            record::SH_WRAPPER_PATH,
            record::PS1_WRAPPER_PATH,
        ] {
            lines.push(format!("\"{relative}\" = [\"{}\"]", self.digest(relative)));
        }
        lines.join("\n")
    }

    /// Write `guard.toml` with the copies' digests and these section lines, the
    /// `[accepted]` ones first.
    fn record(&self, sections: &str) {
        let guard = self.guard();
        let digest = |name: &str| hex_digest(&std::fs::read(guard.join(name)).expect("copy"));
        let text = format!(
            "format = 1\ntemplate = 1\nwrapper = \"{}\"\npin = \"{}\"\n\n[accepted]\n{sections}\n",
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

    fn check(&self) -> Checked {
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
    assert_eq!(PRE_PUSH.lines().nth(1), Some(MARKER));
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
fn the_zipapp_guard_on_a_tree_on_the_pin_layout_names_the_native_install() {
    let repository = Repository::new();
    // The zipapp guard as a clone kept it, its pins those of a tree before the move.
    let pins = [
        ("relkit.toml", repository.digest("relkit.toml")),
        (pin::ZIPAPP_PATH, hex_digest(ZIPAPP)),
        (".betterleaks.toml", String::new()),
    ]
    .map(|(path, digest)| (path.to_owned(), digest))
    .to_vec();
    repository.hook("pre-push", &hook_content(&pins));
    repository.hook("commit-msg", ZIPAPP_COMMIT_MSG);
    let pre_push = repository.hooks().join("pre-push");
    let commit_msg = repository.hooks().join("commit-msg");
    let checked = repository.check();
    assert_eq!(
        checked.failure.as_deref(),
        Some(
            format!(
                "owner pre-push guard has drifted: {}; the hook is the zipapp guard, which runs \
                 .github/relkit.pyz, and this tree is on the pin layout; review it, then run \
                 `.github/relkit protect install`",
                pre_push.display()
            )
            .as_str()
        )
    );
    assert_eq!(
        checked.commit_warning.as_deref(),
        Some(
            format!(
                "owner commit guard has drifted: {}; the hook is the zipapp guard, and this tree \
                 is on the pin layout; run `.github/relkit protect install`",
                commit_msg.display()
            )
            .as_str()
        )
    );
    // Any other hook with the marker line is drift that names no layout.
    repository.hook("pre-push", &format!("#!/bin/sh\n{MARKER}\nexit 0\n"));
    let problem = repository.problem().expect("drifted");
    assert!(
        problem.contains("is not the native release-kit guard"),
        "{problem}"
    );
}

#[test]
fn a_native_hook_on_a_tree_on_neither_layout_refuses_it_clearly() {
    let repository = Repository::new();
    std::fs::remove_file(repository_path(&repository.root, pin::PIN_PATH)).expect("remove");
    assert_eq!(
        repository.problem(),
        Some(format!(
            "owner pre-push guard cannot judge this tree: {} has neither .github/relkit.pin \
             nor .github/relkit.pyz, so it is not set up for release-kit; check out a branch \
             that has the pin",
            repository.root.display()
        ))
    );
    // Without the native hook the zipapp guard judges, as the reference does: the
    // zipapp it guards is not there.
    repository.hook("pre-push", "#!/bin/sh\nexit 0\n");
    let problem = repository.problem().expect("the zipapp guard refuses");
    assert!(
        problem.starts_with(
            "owner pre-push guard cannot be verified: guarded publication input is \
             unavailable: "
        ),
        "{problem}"
    );
}

#[test]
fn a_tree_on_neither_layout_is_told_of_the_installation_from_a_tree_on_the_pin_layout() {
    // The installation refuses a tree on neither layout whatever its hooks: an unmanaged
    // pre-push hook is not named with a retry here, which would refuse again.
    let install = "run `relkit protect install` in a worktree on the pin layout, such as this \
                   one once a branch that has the pin is checked out";
    let repository = Repository::new();
    std::fs::remove_file(repository_path(&repository.root, pin::PIN_PATH)).expect("remove");
    let not_set_up = format!(
        "{} has neither .github/relkit.pin nor .github/relkit.pyz, so it is not set up for \
         release-kit",
        repository.root.display()
    );
    let refusal = || {
        super::super::install::plan(&repository.root, &Cancel::new())
            .expect_err("refused on neither layout")
    };
    let pin_it = "pin relkit in it with `relkit update --init`, which installs the guard too, \
                  or check out a branch that has the pin";
    assert_eq!(refusal(), format!("{not_set_up}; {pin_it}"));
    repository.hook("pre-push", "#!/bin/sh\nexit 0\n");
    assert_eq!(refusal(), format!("{not_set_up}; {pin_it}"));

    // A deleted pre-push hook beside a record that parses: the native guard judges, and
    // names the installation that works, which is not the one in this tree.
    let hooks = repository.hooks();
    std::fs::remove_file(hooks.join("pre-push")).expect("remove the pre-push hook");
    let checked = repository.check();
    assert_eq!(
        checked.failure,
        Some(format!(
            "owner pre-push guard is not installed at {}; {install}",
            hooks.join("pre-push").display()
        ))
    );
    // The native commit hook with no record beside it.
    let record = repository.guard().join(RECORD);
    std::fs::remove_file(&record).expect("remove the record");
    assert_eq!(
        repository.check().commit_warning,
        Some(format!(
            "owner commit guard has no record at {}; {install}",
            record.display()
        ))
    );
    // Without a record the zipapp check judges both hooks, and names the same.
    std::fs::remove_file(hooks.join("commit-msg")).expect("remove the commit hook");
    let checked = repository.check();
    assert_eq!(
        checked.failure,
        Some(format!(
            "owner pre-push guard is not installed at {}; {install}",
            hooks.join("pre-push").display()
        ))
    );
    assert_eq!(
        checked.commit_warning,
        Some(format!(
            "owner commit guard is not installed at {}; {install}",
            hooks.join("commit-msg").display()
        ))
    );
    assert_eq!(
        super::super::native_damage(&repository.root, Layout::Neither),
        None
    );
}

#[test]
fn a_tree_on_the_zipapp_layout_under_the_native_hooks_is_judged_by_legacy() {
    let repository = Repository::on_the_zipapp_layout();
    // The record accepts relkit.toml and the absent secret policy but has no [legacy]
    // set for the zipapp yet.
    let problem = repository.problem().expect("no legacy set");
    assert!(
        problem.contains(&format!(
            "\n  .github/relkit.pyz: current {}; the record has no set for it in [legacy]\n",
            hex_digest(ZIPAPP)
        )),
        "{problem}"
    );
    // The pin and the wrappers are not inputs of this tree.
    assert_eq!(problem.matches(": current ").count(), 1, "{problem}");
    assert!(!problem.contains("missing from the tree"), "{problem}");
    let accepted = format!(
        "\"relkit.toml\" = [\"{}\"]\n\".betterleaks.toml\" = [\"absent\"]\n",
        repository.digest("relkit.toml")
    );
    let legacy = format!(
        "[legacy]\n\".github/relkit.pyz\" = [\"{}\"]",
        hex_digest(ZIPAPP)
    );
    repository.record(&format!("{accepted}\n{legacy}"));
    let checked = repository.check();
    assert_eq!((checked.failure, checked.commit_warning), (None, None));
    // A zipapp digest only [accepted] holds is not reviewed for this layout.
    repository.record(&format!(
        "{accepted}\".github/relkit.pyz\" = [\"{}\"]\n",
        hex_digest(ZIPAPP)
    ));
    assert!(
        repository
            .problem()
            .expect("accepted is not legacy")
            .contains("the record has no set for it in [legacy]")
    );
    // A changed zipapp or policy is named by the native guard.
    repository.record(&format!("{accepted}\n{legacy}"));
    repository.write(pin::ZIPAPP_PATH, b"another projection");
    repository.write("relkit.toml", b"[exposure]\nexclude = []\n");
    let problem = repository.problem().expect("changed inputs");
    assert!(problem.starts_with("owner pre-push guard has drifted: "));
    for relative in ["relkit.toml", ".github/relkit.pyz"] {
        assert!(
            problem.contains(&format!(
                "\n  {relative}: current {} is not among the 1 reviewed",
                repository.digest(relative)
            )),
            "{relative}: {problem}"
        );
    }
}

#[test]
fn each_hook_is_judged_by_what_it_is_on_a_tree_on_the_zipapp_layout() {
    let repository = Repository::on_the_zipapp_layout();
    repository.record(&format!(
        "\"relkit.toml\" = [\"{}\"]\n\".betterleaks.toml\" = [\"absent\"]\n\n[legacy]\n\
         \".github/relkit.pyz\" = [\"{}\"]",
        repository.digest("relkit.toml"),
        hex_digest(ZIPAPP)
    ));
    // The zipapp commit guard beside the native pre-push hook is judged as the zipapp
    // commit guard: intact with its copy.
    repository.hook("commit-msg", ZIPAPP_COMMIT_MSG);
    std::fs::write(
        repository.hooks().join(super::super::COMMIT_COPY),
        b"a projection",
    )
    .expect("commit copy");
    let checked = repository.check();
    assert_eq!((checked.failure, checked.commit_warning), (None, None));
    // The zipapp pre-push guard on such a tree is the zipapp guard's to judge.
    let pins = [
        ("relkit.toml", repository.digest("relkit.toml")),
        (pin::ZIPAPP_PATH, hex_digest(ZIPAPP)),
        (".betterleaks.toml", String::new()),
    ]
    .map(|(path, digest)| (path.to_owned(), digest))
    .to_vec();
    repository.hook("pre-push", &hook_content(&pins));
    assert_eq!(repository.problem(), None);
}

#[test]
fn each_input_outside_its_reviewed_set_is_named() {
    for relative in [
        "relkit.toml",
        pin::PIN_PATH,
        record::SH_WRAPPER_PATH,
        record::PS1_WRAPPER_PATH,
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
fn an_input_the_record_has_no_set_for_is_named() {
    let repository = Repository::new();
    let accepted = repository.accepting_the_tree();
    let without: Vec<&str> = accepted
        .lines()
        .filter(|line| !line.starts_with("\".github/relkit.ps1\""))
        .collect();
    repository.record(&without.join("\n"));
    let problem = repository.problem().expect("no set");
    assert!(
        problem.contains(&format!(
            "\n  .github/relkit.ps1: current {}; the record has no set for it\n",
            repository.digest(record::PS1_WRAPPER_PATH)
        )),
        "{problem}"
    );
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
    std::fs::remove_file(repository_path(&repository.root, record::PS1_WRAPPER_PATH)).unwrap();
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
    assert!(
        warning.ends_with("; run `relkit protect install`"),
        "{warning}"
    );
}

#[test]
fn a_missing_hook_or_record_names_what_to_install() {
    let repository = Repository::new();
    std::fs::remove_file(repository.guard().join(RECORD)).unwrap();
    let problem = repository.problem().expect("no record");
    assert!(problem.starts_with("owner pre-push guard has no record at "));
    std::fs::remove_file(repository.hooks().join("pre-push")).unwrap();
    let problem = repository.problem().expect("no hook");
    assert!(problem.starts_with("owner pre-push guard is not installed at "));
}

#[test]
fn a_commit_is_told_to_restore_a_required_input_and_to_refresh_any_other() {
    let digest = |seed: char| seed.to_string().repeat(64);
    let text = format!(
        "format = 1\ntemplate = 1\nwrapper = \"{d}\"\npin = \"{d}\"\n\n[accepted]\n\
         \".betterleaks.toml\" = [\"{d}\"]\n\".github/relkit\" = [\"{d}\"]\n\
         \"relkit.toml\" = [\"{d}\"]\n",
        d = digest('d')
    );
    let record = record::parse(text.as_bytes()).expect("a record");
    let input = |path: &str, optional: bool| Input {
        path: path.to_owned(),
        section: Section::Accepted,
        optional,
    };
    let gone = || Err(std::io::Error::from(ErrorKind::NotFound));
    // The guard's own split: a required input that is not found is missing, an optional
    // one is the absence a set may hold, and a changed file has a new digest.
    let observed = vec![
        (
            input(".github/relkit", false),
            record::classify(gone(), false),
        ),
        (
            input(".betterleaks.toml", true),
            record::classify(gone(), true),
        ),
        (
            input("relkit.toml", false),
            record::classify(Ok(b"[exposure]\n".to_vec()), false),
        ),
    ];
    let warnings: Vec<(String, String)> = input_changes(&record, observed)
        .iter()
        .map(|drift| (drift.input.clone(), commit_warning(drift, Layout::Pin)))
        .collect();
    assert_eq!(warnings.len(), 3, "{warnings:?}");
    let refresh = "the push will need `relkit update --refresh-guard` once the change is reviewed";
    let (name, required) = &warnings[0];
    assert_eq!(name, ".github/relkit");
    assert_eq!(
        required,
        "this commit changes .github/relkit, which the owner pre-push guard pins: missing \
         from the tree; it is a required guarded input, so the push will be refused until \
         .github/relkit is restored"
    );
    assert!(!required.contains("--refresh-guard"), "{required}");
    for (name, warning) in &warnings[1..] {
        assert!(
            warning.starts_with(&format!(
                "this commit changes {name}, which the owner pre-push guard pins: current "
            )),
            "{warning}"
        );
        assert!(warning.ends_with(refresh), "{warning}");
    }
    assert!(
        warnings[1].1.contains("current absent is not among"),
        "{}",
        warnings[1].1
    );
}

#[test]
fn a_commit_that_deletes_the_file_of_the_layout_is_told_to_restore_it() {
    // The pin and, on a branch from before the move, the zipapp put the tree on its
    // layout; deleted, they leave it on neither, which no refresh can record.
    let restore = |relative: &str| {
        format!(
            "this commit changes {relative}, which the owner pre-push guard pins: missing \
             from the tree; it is a required guarded input, so the push will be refused until \
             {relative} is restored"
        )
    };
    let on_the_pin = Repository::new();
    std::fs::remove_file(repository_path(&on_the_pin.root, pin::PIN_PATH)).expect("remove");
    assert_eq!(
        commit_warnings(&on_the_pin.root, &[pin::PIN_PATH.to_owned()]),
        vec![(pin::PIN_PATH.to_owned(), restore(pin::PIN_PATH))]
    );
    // A commit that does not touch it is told nothing, and neither is one the native
    // guard does not judge.
    assert_eq!(
        commit_warnings(&on_the_pin.root, &["README.md".to_owned()]),
        Vec::new()
    );
    on_the_pin.hook("pre-push", "#!/bin/sh\nexit 0\n");
    assert_eq!(
        commit_warnings(&on_the_pin.root, &[pin::PIN_PATH.to_owned()]),
        Vec::new()
    );

    let on_the_zipapp = Repository::on_the_zipapp_layout();
    std::fs::remove_file(repository_path(&on_the_zipapp.root, pin::ZIPAPP_PATH)).expect("remove");
    assert_eq!(
        commit_warnings(&on_the_zipapp.root, &[pin::ZIPAPP_PATH.to_owned()]),
        vec![(pin::ZIPAPP_PATH.to_owned(), restore(pin::ZIPAPP_PATH))]
    );
}

#[test]
fn a_damaged_guard_of_a_tree_on_the_zipapp_layout_names_the_installation_on_the_pin_layout() {
    let install = "run `relkit protect install` in a worktree on the pin layout";
    let repository = Repository::on_the_zipapp_layout();
    let (hooks, guard) = (repository.hooks(), repository.guard());
    let record = guard.join(RECORD);
    let text = std::fs::read(&record).expect("record");

    std::fs::remove_file(&record).expect("remove the record");
    let checked = repository.check();
    assert_eq!(
        checked.failure.as_deref(),
        Some(
            format!(
                "owner pre-push guard has no record at {}; {install}",
                record.display()
            )
            .as_str()
        )
    );
    assert_eq!(
        checked.commit_warning.as_deref(),
        Some(
            format!(
                "owner commit guard has no record at {}; {install}",
                record.display()
            )
            .as_str()
        )
    );

    std::fs::write(&record, "format = 1\n[accepted\n").expect("invalid record");
    let problem = repository.problem().expect("invalid record");
    assert!(
        problem.starts_with(&format!(
            "owner pre-push guard record {} is invalid: ",
            record.display()
        )),
        "{problem}"
    );
    assert!(problem.ends_with(&format!("; {install}")), "{problem}");
    std::fs::write(&record, &text).expect("record");

    let copy = guard.join(WRAPPER);
    let wrapper = std::fs::read(&copy).expect("copy");
    std::fs::remove_file(&copy).expect("remove the copy");
    assert_eq!(
        repository.problem(),
        Some(format!(
            "owner pre-push guard runs {}, which is missing; {install}",
            copy.display()
        ))
    );
    std::fs::write(&copy, b"#!/bin/sh\nexit 0\n").expect("changed copy");
    let problem = repository.problem().expect("changed copy");
    assert!(
        problem.starts_with("owner pre-push guard copy has drifted: "),
        "{problem}"
    );
    assert!(
        problem.ends_with(&format!("; review it, then {install}")),
        "{problem}"
    );
    std::fs::write(&copy, wrapper).expect("copy");

    // Beside the native pre-push hook the commit hook that is not the native one is
    // judged as the zipapp commit guard, and the native installation rewrites it.
    let commit = hooks.join("commit-msg");
    std::fs::remove_file(&commit).expect("remove the commit hook");
    assert_eq!(
        repository.check().commit_warning,
        Some(format!(
            "owner commit guard is not installed at {}; {install}",
            commit.display()
        ))
    );
    repository.hook("commit-msg", &COMMIT_MSG.replace("--owner", "--owner "));
    assert_eq!(
        repository.check().commit_warning,
        Some(format!(
            "owner commit guard has drifted: {}; {install}",
            commit.display()
        ))
    );
    repository.hook("commit-msg", ZIPAPP_COMMIT_MSG);
    assert_eq!(
        repository.check().commit_warning,
        Some(format!(
            "owner commit guard runs {}, which is missing; {install}",
            hooks.join(super::super::COMMIT_COPY).display()
        ))
    );
    repository.hook("commit-msg", COMMIT_MSG);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for (name, which) in [("pre-push", "pre-push"), ("commit-msg", "commit")] {
            let path = hooks.join(name);
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("mode");
            let checked = repository.check();
            let said = if name == "pre-push" {
                checked.failure
            } else {
                checked.commit_warning
            };
            assert_eq!(
                said,
                Some(format!(
                    "owner {which} guard is not executable: {}; {install}",
                    path.display()
                ))
            );
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("mode");
        }
    }

    // Outside that setting the texts name the installation that works in the tree itself:
    // on the pin layout this relkit's, under the zipapp guard the zipapp's.
    let on_the_pin = Repository::new();
    let record = on_the_pin.guard().join(RECORD);
    std::fs::remove_file(&record).expect("remove the record");
    assert_eq!(
        on_the_pin.problem(),
        Some(format!(
            "owner pre-push guard has no record at {}; run `relkit protect install`",
            record.display()
        ))
    );
    let pins = [
        ("relkit.toml", repository.digest("relkit.toml")),
        (pin::ZIPAPP_PATH, hex_digest(ZIPAPP)),
        (".betterleaks.toml", String::new()),
    ]
    .map(|(path, digest)| (path.to_owned(), digest))
    .to_vec();
    repository.hook("pre-push", &hook_content(&pins));
    std::fs::remove_file(&commit).expect("remove the commit hook");
    assert_eq!(
        repository.check().commit_warning,
        Some(format!(
            "owner commit guard is not installed at {}; run `python .github/relkit.pyz \
             protect install`",
            commit.display()
        ))
    );
}

#[test]
fn a_deleted_pre_push_hook_beside_the_record_is_named_with_the_installation_on_the_pin_layout() {
    let install = "run `relkit protect install` in a worktree on the pin layout";
    let repository = Repository::on_the_zipapp_layout();
    let hook = repository.hooks().join("pre-push");
    std::fs::remove_file(&hook).expect("remove the pre-push hook");

    // The record still parses, so the native guard judges the tree: the same failure,
    // with the installation that works from this tree's repository.
    let checked = repository.check();
    assert_eq!(
        checked.failure,
        Some(format!(
            "owner pre-push guard is not installed at {}; {install}",
            hook.display()
        ))
    );
    assert_eq!(checked.commit_warning, None);
    let damage = format!("has no pre-push hook at {}; {install}", hook.display());
    assert_eq!(
        super::super::native_damage(&repository.root, Layout::Zipapp),
        Some(damage.clone())
    );
    let refusal = super::super::install::plan(&repository.root, &Cancel::new())
        .expect_err("refused on the zipapp layout");
    assert!(
        refusal.ends_with(&format!(
            ", and the installed guard is the native one; the native guard {damage}"
        )),
        "{refusal}"
    );
    assert!(!refusal.contains("python"), "{refusal}");

    // A record that does not parse says nothing of which guard wrote it: the zipapp check
    // judges the tree, as before, and names the zipapp's installation.
    let record = repository.guard().join(RECORD);
    let text = std::fs::read(&record).expect("record");
    std::fs::write(&record, "format = 1\n[accepted\n").expect("invalid record");
    assert_eq!(
        repository.problem(),
        Some(format!(
            "owner pre-push guard is not installed at {}; run `python .github/relkit.pyz \
             protect install`",
            hook.display()
        ))
    );
    assert_eq!(
        super::super::native_damage(&repository.root, Layout::Zipapp),
        None
    );
    std::fs::write(&record, &text).expect("record");

    // Under the native hook, a damaged record is named by the installation's refusal too.
    repository.hook("pre-push", PRE_PUSH);
    assert_eq!(
        super::super::native_damage(&repository.root, Layout::Zipapp),
        None
    );
    std::fs::remove_file(&record).expect("remove the record");
    let refusal = super::super::install::plan(&repository.root, &Cancel::new())
        .expect_err("refused on the zipapp layout");
    assert!(
        refusal.ends_with(&format!(
            ", and the installed guard is the native one; the native guard has no record at {}; \
             {install}",
            record.display()
        )),
        "{refusal}"
    );

    // On the pin layout the installation in the tree itself writes the hook again.
    let on_the_pin = Repository::new();
    let hook = on_the_pin.hooks().join("pre-push");
    std::fs::remove_file(&hook).expect("remove the pre-push hook");
    assert_eq!(
        on_the_pin.problem(),
        Some(format!(
            "owner pre-push guard is not installed at {}; run `relkit protect install`",
            hook.display()
        ))
    );
}

#[test]
fn a_hook_of_neither_guard_beside_the_record_is_named_with_the_installation_on_the_pin_layout() {
    let install = "run `relkit protect install` in a worktree on the pin layout";
    let repository = Repository::on_the_zipapp_layout();
    let hook = repository.hooks().join("pre-push");
    let path = hook.display();
    let drifted = format!(
        "owner pre-push guard has drifted: {path}; pre-push hook {path} is neither the native \
         release-kit guard nor an intact zipapp guard template, and the native guard's record \
         is beside it; "
    );
    let unmanaged = format!(
        "release-kit did not write it, so the installation refuses to replace it: move it \
         aside or fold its checks into a compatible dispatcher, then {install}"
    );
    let refusal = || {
        super::super::install::plan(&repository.root, &Cancel::new())
            .expect_err("refused on the zipapp layout")
    };

    // A script release-kit did not write: the native guard judges the tree, and the
    // installation in this tree names the one that replaces the hook once it is moved
    // aside, instead of a retry here.
    repository.hook("pre-push", "#!/bin/sh\nexit 0\n");
    let checked = repository.check();
    assert_eq!(checked.failure, Some(format!("{drifted}{unmanaged}")));
    assert_eq!(checked.commit_warning, None);
    let damage = format!(
        "has another pre-push hook at {path}, neither its own nor an intact zipapp guard \
         template; {unmanaged}"
    );
    assert_eq!(
        super::super::native_damage(&repository.root, Layout::Zipapp),
        Some(damage.clone())
    );
    let refused = refusal();
    assert!(
        refused.ends_with(&format!(
            ", and the installed guard is the native one; the native guard {damage}"
        )),
        "{refused}"
    );

    // A hook release-kit wrote, damaged: the installation writes the native one over it.
    repository.hook("pre-push", &format!("#!/bin/sh\n{MARKER}\nexit 0\n"));
    let review = format!("review it, then {install}");
    assert_eq!(repository.problem(), Some(format!("{drifted}{review}")));
    let refused = refusal();
    assert!(
        refused.ends_with(&format!(
            "; the native guard has another pre-push hook at {path}, neither its own nor an \
             intact zipapp guard template; {review}"
        )),
        "{refused}"
    );
    assert!(!refused.contains("python"), "{refused}");

    // A record that does not parse says nothing of which guard wrote it: the zipapp check
    // judges the tree, as before, naming the zipapp's installation, which writes its guard
    // over a hook release-kit wrote and refuses one it did not.
    let record = repository.guard().join(RECORD);
    std::fs::write(&record, "format = 1\n[accepted\n").expect("invalid record");
    let not_intact = format!(
        "owner pre-push guard has drifted: {path}; pre-push hook {path} is not an intact \
         supported release-kit guard template; "
    );
    let zipapp_install = "run `python .github/relkit.pyz protect install`";
    assert_eq!(
        repository.problem(),
        Some(format!(
            "{not_intact}review it, then {zipapp_install}; manual owner review is required"
        ))
    );
    assert_eq!(
        super::super::native_damage(&repository.root, Layout::Zipapp),
        None
    );
    repository.hook("pre-push", "#!/bin/sh\nexit 0\n");
    assert_eq!(
        repository.problem(),
        Some(format!(
            "{not_intact}release-kit did not write it, so the installation refuses to replace \
             it: move it aside or fold its checks into a compatible dispatcher, then \
             {zipapp_install}; manual owner review is required"
        ))
    );
    // This relkit's installation refuses the tree for its layout, not the hook with a
    // retry here.
    let refused = refusal();
    assert!(
        refused.ends_with(&format!(
            "install the zipapp guard with `python {} protect install`",
            pin::ZIPAPP_PATH
        )),
        "{refused}"
    );
    assert!(!refused.contains("retry"), "{refused}");

    // On the pin layout the text is the one for any other hook there, and names the same
    // two ways as on the zipapp layout: the installation in this tree writes the native
    // hook over one release-kit wrote and refuses one it did not.
    let on_the_pin = Repository::new();
    let hook = on_the_pin.hooks().join("pre-push");
    let not_native = format!(
        "owner pre-push guard has drifted: {path}; pre-push hook {path} is not the native \
         release-kit guard a tree on the pin layout needs; ",
        path = hook.display()
    );
    on_the_pin.hook("pre-push", "#!/bin/sh\nexit 0\n");
    assert_eq!(
        on_the_pin.problem(),
        Some(format!(
            "{not_native}release-kit did not write it, so the installation refuses to replace \
             it: move it aside or fold its checks into a compatible dispatcher, then run \
             `relkit protect install`"
        ))
    );
    let hooks_of = |root: &std::path::Path| super::super::install::check_hooks(root, root);
    let refused = hooks_of(&on_the_pin.root).expect_err("an unmanaged hook is refused");
    assert!(
        refused.starts_with("refusing to replace an unmanaged repository pre-push hook: "),
        "{refused}"
    );
    on_the_pin.hook("pre-push", &format!("#!/bin/sh\n{MARKER}\nexit 0\n"));
    assert_eq!(
        on_the_pin.problem(),
        Some(format!(
            "{not_native}review it, then run `relkit protect install`"
        ))
    );
    hooks_of(&on_the_pin.root).expect("a hook release-kit wrote is replaced");
}

#[test]
fn an_intact_zipapp_template_beside_the_record_is_judged_by_the_zipapp_check() {
    let repository = Repository::on_the_zipapp_layout();
    let hook = repository.hooks().join("pre-push");
    // The template pins a policy the tree no longer has: intact, whatever it pins.
    let pins = [
        ("relkit.toml", "0".repeat(64)),
        (pin::ZIPAPP_PATH, hex_digest(ZIPAPP)),
        (".betterleaks.toml", String::new()),
    ]
    .map(|(path, digest)| (path.to_owned(), digest))
    .to_vec();
    repository.hook("pre-push", &hook_content(&pins));
    assert!(
        record::parse(&std::fs::read(repository.guard().join(RECORD)).expect("record")).is_ok()
    );

    let problem = repository.problem().expect("drifted template");
    assert!(
        problem.starts_with(&format!(
            "owner pre-push guard has drifted: {}\n  ",
            hook.display()
        )),
        "{problem}"
    );
    assert!(
        problem.ends_with(
            "then run `python .github/relkit.pyz update --refresh-guard` (or `python \
             .github/relkit.pyz protect install`)."
        ),
        "{problem}"
    );
    assert!(!super::super::native_installed(&repository.root));
    assert_eq!(
        super::super::native_damage(&repository.root, Layout::Zipapp),
        None
    );
    let refused = super::super::install::plan(&repository.root, &Cancel::new())
        .expect_err("refused on the zipapp layout");
    assert!(
        refused.ends_with(&format!(
            "install the zipapp guard with `python {} protect install`",
            pin::ZIPAPP_PATH
        )),
        "{refused}"
    );
}

#[test]
fn a_path_is_one_shell_word() {
    let word = super::super::shell_word;
    assert_eq!(
        word("/home/someone/repo/.git/hooks/commit-msg"),
        "/home/someone/repo/.git/hooks/commit-msg"
    );
    assert_eq!(word("/home/some one/it's"), r"'/home/some one/it'\''s'");
    assert_eq!(word(""), "''");
}

#[cfg(unix)]
#[test]
fn an_own_commit_hook_that_is_not_executable_is_named_with_chmod() {
    use std::os::unix::fs::PermissionsExt;
    let own = "#!/bin/sh\nrelkit audit --commit --owner --message \"$1\"\n";
    let not_executable = |repository: &Repository| {
        let path = repository.hooks().join("commit-msg");
        repository.hook("commit-msg", own);
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("mode");
        let said = repository.check().commit_warning;
        assert_eq!(
            said,
            Some(format!(
                "owner commit guard is not executable: {path}; it is the repository's own \
                 commit-msg hook, which `relkit protect install` leaves as it is, so make it \
                 executable with `chmod +x {path}`",
                path = path.display()
            ))
        );
    };
    // Judged by the native guard, on the pin layout and on the zipapp layout.
    not_executable(&Repository::new());
    let repository = Repository::on_the_zipapp_layout();
    not_executable(&repository);
    // Judged by the zipapp guard.
    let pins = [
        ("relkit.toml", repository.digest("relkit.toml")),
        (pin::ZIPAPP_PATH, hex_digest(ZIPAPP)),
        (".betterleaks.toml", String::new()),
    ]
    .map(|(path, digest)| (path.to_owned(), digest))
    .to_vec();
    repository.hook("pre-push", &hook_content(&pins));
    not_executable(&repository);
}
