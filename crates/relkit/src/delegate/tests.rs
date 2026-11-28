use std::cell::RefCell;
use std::collections::HashMap;

use super::*;

/// Facts set by a test, recording each directory the top was looked up from.
#[derive(Default)]
struct Fake {
    cached: bool,
    variables: HashMap<&'static str, OsString>,
    top: Option<PathBuf>,
    lookups: RefCell<Vec<PathBuf>>,
}

impl Facts for Fake {
    fn running_from_cache(&self) -> bool {
        self.cached
    }

    fn variable(&self, name: &str) -> Option<OsString> {
        self.variables.get(name).cloned()
    }

    fn top(&self, directory: &Path) -> Option<PathBuf> {
        self.lookups.borrow_mut().push(directory.to_owned());
        self.top.clone()
    }
}

fn arguments(words: &[&str]) -> Vec<OsString> {
    std::iter::once("relkit")
        .chain(words.iter().copied())
        .map(OsString::from)
        .collect()
}

/// A tree holding the files `files` names, by path relative to it.
fn tree(files: &[&str]) -> tempfile::TempDir {
    let directory = tempfile::tempdir().expect("directory");
    for file in files {
        let path = directory.path().join(file);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("directory");
        std::fs::write(&path, b"format 1\n").expect("file");
    }
    directory
}

fn pinned_tree() -> tempfile::TempDir {
    tree(&[pin::PIN_PATH])
}

#[test]
fn each_rule_wins_over_every_later_one() {
    let pinned = pinned_tree();
    let top = pinned.path().to_owned();
    let mut facts = Fake {
        cached: true,
        variables: HashMap::from([(ENVIRONMENT, OsString::from("0"))]),
        top: Some(top.clone()),
        ..Fake::default()
    };
    let update = arguments(&["update"]);

    assert_eq!(
        decide(&update, &facts),
        Ok(Decision::Itself(Itself::Pinned))
    );
    facts.cached = false;
    assert_eq!(
        decide(&update, &facts),
        Ok(Decision::Itself(Itself::Disabled))
    );
    facts.variables.clear();
    assert_eq!(
        decide(&update, &facts),
        Ok(Decision::Itself(Itself::Update))
    );
    // The first three rules decide without looking for a repository.
    assert!(facts.lookups.borrow().is_empty());

    assert_eq!(
        decide(&arguments(&["audit"]), &facts),
        Ok(Decision::Delegate {
            top: top.clone(),
            cwd: Some(top)
        })
    );
    facts.top = Some(tree(&[pin::ZIPAPP_PATH]).path().to_owned());
    assert_eq!(
        decide(&arguments(&["audit"]), &facts),
        Ok(Decision::Itself(Itself::Unpinned)),
        "a tree on the zipapp layout"
    );
    facts.top = Some(tree(&[]).path().to_owned());
    assert_eq!(
        decide(&arguments(&["audit"]), &facts),
        Ok(Decision::Itself(Itself::Unpinned)),
        "a tree without release-kit"
    );
    facts.top = None;
    assert_eq!(
        decide(&arguments(&["audit"]), &facts),
        Ok(Decision::Itself(Itself::Unpinned)),
        "no repository"
    );
}

#[test]
fn a_pin_beside_the_zipapp_is_still_the_pin() {
    let both = tree(&[pin::PIN_PATH, pin::ZIPAPP_PATH]);
    let facts = Fake {
        top: Some(both.path().to_owned()),
        ..Fake::default()
    };
    assert!(matches!(
        decide(&arguments(&["audit"]), &facts),
        Ok(Decision::Delegate { .. })
    ));
}

#[test]
fn only_a_delegate_variable_of_zero_keeps_this_build() {
    let pinned = pinned_tree();
    for value in ["1", "", "false", "00", " 0"] {
        let facts = Fake {
            variables: HashMap::from([(ENVIRONMENT, OsString::from(value))]),
            top: Some(pinned.path().to_owned()),
            ..Fake::default()
        };
        assert!(
            matches!(
                decide(&arguments(&["audit"]), &facts),
                Ok(Decision::Delegate { .. })
            ),
            "RELKIT_DELEGATE={value:?}"
        );
    }
}

#[test]
fn update_is_the_first_argument_that_is_not_an_option() {
    let pinned = pinned_tree();
    let facts = Fake {
        top: Some(pinned.path().to_owned()),
        ..Fake::default()
    };
    let decided = |words: &[&str]| decide(&arguments(words), &facts).expect("decided");
    assert_eq!(
        decided(&["--json", "update", "--dry-run"]),
        Decision::Itself(Itself::Update)
    );
    for words in [
        &["audit", "--root", "update"][..],
        &["notes", "update"],
        &["--", "update"],
        &["updates"],
    ] {
        assert!(
            matches!(decided(words), Decision::Delegate { .. }),
            "{words:?}"
        );
    }
}

#[test]
fn the_root_is_the_last_root_option_before_a_double_dash() {
    let root = |words: &[&str]| {
        let all = arguments(words);
        root_argument(options(&all)).map(|value| value.to_string_lossy().into_owned())
    };
    assert_eq!(root(&["audit"]), None);
    assert_eq!(root(&["audit", "--root", "a"]).as_deref(), Some("a"));
    assert_eq!(root(&["audit", "--root=a b"]).as_deref(), Some("a b"));
    assert_eq!(
        root(&["audit", "--root", "a", "--root=b"]).as_deref(),
        Some("b")
    );
    assert_eq!(
        root(&["audit", "--root", "a", "--", "--root", "b"]).as_deref(),
        Some("a")
    );
    assert_eq!(root(&["audit", "--root"]), None);
    assert_eq!(root(&["audit", "--rooted", "a"]), None);
}

#[test]
fn the_repository_is_looked_up_from_the_root_and_runs_from_its_top_only_without_one() {
    let pinned = pinned_tree();
    let top = pinned.path().to_owned();
    let facts = Fake {
        top: Some(top.clone()),
        ..Fake::default()
    };

    assert_eq!(
        decide(&arguments(&["audit", "--root", "elsewhere/x"]), &facts),
        Ok(Decision::Delegate {
            top: top.clone(),
            cwd: None
        }),
        "an explicit root may be relative to where it was typed"
    );
    assert_eq!(
        decide(&arguments(&["audit"]), &facts),
        Ok(Decision::Delegate {
            top: top.clone(),
            cwd: Some(top)
        })
    );
    assert_eq!(
        *facts.lookups.borrow(),
        [PathBuf::from("elsewhere/x"), PathBuf::from(".")]
    );
}

#[test]
fn a_pin_that_is_not_a_file_is_refused_by_name() {
    let directory = tempfile::tempdir().expect("directory");
    std::fs::create_dir_all(directory.path().join(pin::PIN_PATH)).expect("a directory");
    let facts = Fake {
        top: Some(directory.path().to_owned()),
        ..Fake::default()
    };
    let refused = decide(&arguments(&["audit"]), &facts).expect_err("refused");
    assert!(refused.contains(pin::PIN_PATH), "{refused}");
}

fn git(directory: &Path, words: &[&str]) {
    let status = std::process::Command::new("git")
        .args(words)
        .current_dir(directory)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("git");
    assert!(status.success(), "git {words:?}");
}

#[test]
fn the_top_is_found_from_a_subdirectory_and_not_outside_a_repository() {
    let directory = tempfile::tempdir().expect("directory");
    let base = dunce::canonicalize(directory.path()).expect("canonical");
    let repository = base.join("repository");
    let deep = repository.join("a").join("b");
    std::fs::create_dir_all(&deep).expect("directories");
    git(&repository, &["init", "--quiet"]);
    let outside = base.join("outside");
    std::fs::create_dir_all(&outside).expect("outside");

    for from in [&repository, &deep] {
        let found = top(from).expect("a top");
        assert_eq!(
            dunce::canonicalize(&found).expect("canonical"),
            repository,
            "from {}",
            from.display()
        );
    }
    // Git looks above a directory outside the repository, so only a directory in no
    // working tree at all says there is none: the temporary directory usually is one.
    if top(&base).is_none() {
        assert_eq!(top(&outside), None);
    }
    assert_eq!(
        top(&base.join("missing")),
        None,
        "a directory that is not there"
    );
}

#[test]
fn the_pinned_build_gets_the_arguments_as_given_and_nothing_in_its_environment() {
    let entry = Path::new("cache").join("relkit");
    let given = arguments(&[
        "audit",
        "--push",
        "",
        "two words",
        "\"quoted\"",
        "naïve",
        "--",
    ]);
    let cwd = Path::new("top");
    let command = delegated(&entry, &given, Some(cwd));

    assert_eq!(command.get_program(), entry.as_os_str());
    let passed: Vec<&OsStr> = command.get_args().collect();
    let expected: Vec<&OsStr> = given[1..].iter().map(OsString::as_os_str).collect();
    assert_eq!(passed, expected);
    // Rule 1 is decided by the path alone: no marker is set for the build and the
    // processes it starts.
    assert_eq!(command.get_envs().count(), 0);
    assert_eq!(command.get_current_dir(), Some(cwd));
    assert_eq!(delegated(&entry, &given, None).get_current_dir(), None);
}

#[cfg(windows)]
#[test]
fn a_contained_child_passes_all_of_its_exit_code() {
    for code in [0u32, 1, 3, 255, 256, 0xC000_013A] {
        let mut command = Command::new("cmd");
        command.args(["/d", "/c", &format!("exit {}", code as i32)]);
        let passed = run_contained(command).expect("ran");
        assert_eq!(passed as u32, code);
    }
}
