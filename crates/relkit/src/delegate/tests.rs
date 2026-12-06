use std::cell::RefCell;
use std::collections::HashMap;
use std::panic::{self, AssertUnwindSafe};

use super::*;

/// A walk that tells whether a pin may decide, as [`walk::may_be_pinned`] does, from
/// the directory it is given and looking at no level outside the fixture's base, the
/// second argument.
type Walker = fn(&Path, &Path, &dyn Fn(&str) -> Option<OsString>) -> bool;

/// Facts set by a test, recording each directory the top was looked up from.
#[derive(Default)]
struct Fake {
    cached: bool,
    variables: HashMap<&'static str, OsString>,
    /// The walk before the lookup and the fixture's base it walks within; without one
    /// the top is always looked up.
    walk: Option<(Walker, PathBuf)>,
    /// Whether Git looks the top up; else it is `top`.
    git: bool,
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

    fn may_be_pinned(&self, directory: &Path) -> bool {
        self.walk
            .as_ref()
            .is_none_or(|(walk, base)| walk(directory, base, &|name| self.variable(name)))
    }

    fn top(&self, directory: &Path) -> Option<PathBuf> {
        self.lookups.borrow_mut().push(directory.to_owned());
        if self.git {
            top(directory)
        } else {
            self.top.clone()
        }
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
    let mut command = std::process::Command::new("git");
    command
        .args(words)
        .current_dir(directory)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .stdout(std::process::Stdio::null());
    crate::git::apart_from_the_machine(&mut command);
    let output = command.output().expect("git");
    assert!(
        output.status.success(),
        "git {words:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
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

/// A directory of its own for a walk's fixture, resolved. The walks below look at
/// nothing above it: what lies there belongs to the machine, not to the case, and a
/// check that keeps its temporary files inside a pinned repository has a pin there.
fn walk_base() -> (tempfile::TempDir, PathBuf) {
    let directory = tempfile::tempdir().expect("directory");
    let base = dunce::canonicalize(directory.path()).expect("canonical");
    (directory, base)
}

/// [`walk::may_be_pinned`] within the fixture's `base`.
fn pinned_within(start: &Path, base: &Path, variable: &dyn Fn(&str) -> Option<OsString>) -> bool {
    walk::walk(start, Some(base), variable, walk::names_another_tree)
}

/// The decision for `audit --root directory`, with `walk` within `base` before Git
/// looks the top up, and the directories the top was looked up from.
fn decided_with(
    walk: Walker,
    base: &Path,
    directory: &Path,
    variables: &[(&'static str, &str)],
) -> (Result<Decision, String>, Vec<PathBuf>) {
    let facts = Fake {
        walk: Some((walk, base.to_owned())),
        git: true,
        variables: variables
            .iter()
            .map(|(name, value)| (*name, OsString::from(value)))
            .collect(),
        ..Fake::default()
    };
    let root = directory.to_string_lossy();
    let decision = decide(&arguments(&["audit", "--root", &root]), &facts);
    (decision, facts.lookups.into_inner())
}

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().expect("parent")).expect("directories");
    std::fs::write(path, text).expect("write");
}

/// A repository `a` beside a tree `b` that holds a pin and that `a`'s `core.worktree`
/// names, so that Git gives `b` as the top from `a`.
fn worktree_elsewhere(base: &Path) -> (PathBuf, PathBuf) {
    let a = base.join("a");
    let b = base.join("b");
    std::fs::create_dir_all(&a).expect("a");
    write(&b.join(pin::PIN_PATH), "format 1\n");
    git(&a, &["init", "--quiet"]);
    let named = b.to_string_lossy().replace('\\', "/");
    git(&a, &["config", "core.worktree", &named]);
    (a, b)
}

/// The pinned build `b` holds is the one decided, as Git gives `b` for the top.
fn assert_delegated_to(decision: Result<Decision, String>, b: &Path, from: &Path) {
    match decision {
        Ok(Decision::Delegate { top, cwd: None }) => assert_eq!(
            dunce::canonicalize(&top).expect("canonical"),
            b,
            "from {}",
            from.display()
        ),
        other => panic!("from {}: {other:?}", from.display()),
    }
}

fn a_tree_without_a_pin_starts_no_git(walk: Walker) {
    let (_directory, base) = walk_base();
    let repository = base.join("repository");
    let deep = repository.join("a").join("b");
    std::fs::create_dir_all(&deep).expect("directories");
    git(&repository, &["init", "--quiet"]);
    for from in [&repository, &deep] {
        let (decision, lookups) = decided_with(walk, &base, from, &[]);
        assert_eq!(decision, Ok(Decision::Itself(Itself::Unpinned)));
        assert_eq!(lookups, Vec::<PathBuf>::new(), "from {}", from.display());
    }
}

fn a_linked_worktree_without_a_pin_starts_no_git(walk: Walker) {
    let (_directory, base) = walk_base();
    let main = base.join("main");
    let linked = base.join("linked");
    std::fs::create_dir_all(&main).expect("main");
    git(&main, &["init", "--quiet", "-b", "main"]);
    git(
        &main,
        &[
            "-c",
            "user.name=Example",
            "-c",
            "user.email=dev@example.invalid",
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "first",
        ],
    );
    git(
        &main,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "linked",
            &linked.to_string_lossy(),
        ],
    );
    assert!(linked.join(".git").is_file(), "a linked worktree's .git");
    let (decision, lookups) = decided_with(walk, &base, &linked, &[]);
    assert_eq!(decision, Ok(Decision::Itself(Itself::Unpinned)));
    assert_eq!(lookups, Vec::<PathBuf>::new());
}

fn a_git_variable_asks_git(walk: Walker) {
    let (_directory, base) = walk_base();
    git(&base, &["init", "--quiet"]);
    for (name, value) in walk::VARIABLES
        .iter()
        .map(|name| (*name, "elsewhere"))
        .chain([("GIT_DIR", "")])
    {
        let (decision, lookups) = decided_with(walk, &base, &base, &[(name, value)]);
        assert_eq!(decision, Ok(Decision::Itself(Itself::Unpinned)), "{name}");
        assert_eq!(lookups, std::slice::from_ref(&base), "{name}={value:?}");
    }
}

fn a_working_tree_elsewhere_keeps_its_pin(walk: Walker) {
    let (_directory, base) = walk_base();
    let (a, b) = worktree_elsewhere(&base);
    let (decision, lookups) = decided_with(walk, &base, &a, &[]);
    assert_delegated_to(decision, &b, &a);
    assert_eq!(lookups, [a]);
}

fn an_include_asks_git(walk: Walker) {
    let (_directory, base) = walk_base();
    for (name, key) in [
        ("include", "include.path"),
        ("include-if", "includeIf.gitdir:elsewhere/.path"),
    ] {
        let repository = base.join(name);
        std::fs::create_dir_all(&repository).expect("repository");
        git(&repository, &["init", "--quiet"]);
        git(&repository, &["config", key, "other.config"]);
        let (decision, lookups) = decided_with(walk, &base, &repository, &[]);
        assert_eq!(decision, Ok(Decision::Itself(Itself::Unpinned)), "{name}");
        assert_eq!(lookups, [repository], "{name}");
    }
}

fn a_worktree_config_extension_starts_no_git(walk: Walker) {
    let (_directory, base) = walk_base();
    git(&base, &["init", "--quiet"]);
    git(&base, &["config", "core.repositoryformatversion", "1"]);
    git(&base, &["config", "extensions.worktreeConfig", "true"]);
    let (decision, lookups) = decided_with(walk, &base, &base, &[]);
    assert_eq!(decision, Ok(Decision::Itself(Itself::Unpinned)));
    assert_eq!(lookups, Vec::<PathBuf>::new());
}

fn a_repository_git_passes_keeps_the_pin_the_next_one_names(walk: Walker) {
    let (_directory, base) = walk_base();
    let (a, b) = worktree_elsewhere(&base);
    // Git takes none of these for a repository and goes on up to `a`. None is named
    // `HEAD` or `config` in any case, which would make `a` look like a repository itself.
    let empty = a.join("empty");
    std::fs::create_dir_all(empty.join(".git")).expect("an empty .git");
    let head = a.join("only-head");
    write(&head.join(".git").join("HEAD"), "ref: refs/heads/main\n");
    let clean = a.join("clean-config");
    write(&clean.join(".git").join("HEAD"), "ref: refs/heads/main\n");
    write(&clean.join(".git").join("config"), "[core]\n");
    for from in [&empty, &head, &clean] {
        let (decision, lookups) = decided_with(walk, &base, from, &[]);
        assert_delegated_to(decision, &b, from);
        assert_eq!(lookups, std::slice::from_ref(from));
    }
}

#[test]
fn a_tree_without_a_pin_is_decided_without_git() {
    a_tree_without_a_pin_starts_no_git(pinned_within);
}

#[test]
fn a_linked_worktree_without_a_pin_is_decided_without_git() {
    a_linked_worktree_without_a_pin_starts_no_git(pinned_within);
}

#[test]
fn git_is_asked_when_a_variable_names_its_repository() {
    a_git_variable_asks_git(pinned_within);
}

#[test]
fn a_core_worktree_elsewhere_keeps_the_pin_of_that_tree() {
    a_working_tree_elsewhere_keeps_its_pin(pinned_within);
}

#[test]
fn git_is_asked_when_a_configuration_includes_another() {
    an_include_asks_git(pinned_within);
}

#[test]
fn a_worktree_config_extension_is_decided_without_git() {
    a_worktree_config_extension_starts_no_git(pinned_within);
}

#[test]
fn a_dot_git_git_does_not_take_keeps_the_pin_the_repository_above_names() {
    a_repository_git_passes_keeps_the_pin_the_next_one_names(pinned_within);
}

#[test]
fn the_walk_sees_a_pin_above_its_start_unless_it_walks_within_the_start() {
    let (_directory, base) = walk_base();
    let inner = base.join("inner");
    std::fs::create_dir_all(&inner).expect("inner");
    write(&base.join(pin::PIN_PATH), "format 1\n");
    assert!(walk::may_be_pinned(&inner, &|_| None));
    assert!(pinned_within(&inner, &base, &|_| None));
    assert!(!pinned_within(&inner, &inner, &|_| None));
}

/// The nearest directory of `start` that holds a `.git` or looks like a repository.
fn nearest_repository(start: &Path) -> Option<PathBuf> {
    let start = dunce::canonicalize(start).ok()?;
    start
        .ancestors()
        .find(|directory| {
            directory.join(".git").exists()
                || (directory.join("HEAD").exists() && directory.join("config").exists())
        })
        .map(Path::to_owned)
}

/// A case of the walk, by name, and the defect that must fail it.
type Case = (&'static str, fn(Walker), Walker);

/// Each case above fails for the defect it is there to catch, put in place of the walk.
#[test]
fn each_walk_case_fails_for_the_defect_it_names() {
    // Git always, as before the walk.
    let before: Walker = |_, _, _| true;
    let ignoring_variables: Walker = |start, base, _| pinned_within(start, base, &|_| None);
    let pins_only: Walker =
        |start, base, variable| walk::walk(start, Some(base), variable, |_| false);
    let worktree_only: Walker = |start, base, variable| {
        walk::walk(start, Some(base), variable, |text| {
            text.to_ascii_lowercase()
                .windows(8)
                .any(|window| window == b"worktree")
        })
    };
    let nearest_only: Walker = |start, base, variable| {
        walk::walk(start, Some(base), variable, |_| false)
            || nearest_repository(start)
                .is_some_and(|level| walk::level_may_be_pinned(&level, walk::names_another_tree))
    };
    // `worktree` anywhere, as in `worktreeConfig`, rather than as a key.
    let substring: Walker = |start, base, variable| {
        walk::walk(start, Some(base), variable, |text| {
            let text = text.to_ascii_lowercase();
            [&b"worktree"[..], b"include"]
                .iter()
                .any(|word| text.windows(word.len()).any(|window| window == *word))
        })
    };
    let cases: [Case; 7] = [
        ("no pin", a_tree_without_a_pin_starts_no_git, before),
        (
            "linked",
            a_linked_worktree_without_a_pin_starts_no_git,
            before,
        ),
        ("variable", a_git_variable_asks_git, ignoring_variables),
        (
            "core.worktree",
            a_working_tree_elsewhere_keeps_its_pin,
            pins_only,
        ),
        ("include", an_include_asks_git, worktree_only),
        (
            "worktreeConfig",
            a_worktree_config_extension_starts_no_git,
            substring,
        ),
        (
            "passed .git",
            a_repository_git_passes_keeps_the_pin_the_next_one_names,
            nearest_only,
        ),
    ];
    for (name, case, defect) in cases {
        let failed = panic::catch_unwind(AssertUnwindSafe(|| case(defect))).is_err();
        assert!(failed, "the {name} case passes with its defect in place");
    }
}

#[test]
fn a_configuration_names_another_tree_by_the_worktree_key_or_an_include() {
    for text in [
        "[core]\n\tworktree = ../b\n",
        "[core]\n\tWorkTree=../b\n",
        "[core]\n\tworktree \t= ../b\n",
        "[core] worktree = ../b\n",
        "[include]\n\tpath = x\n",
        "[includeIf \"gitdir:x/\"]\n\tpath = y\n",
    ] {
        assert!(walk::names_another_tree(text.as_bytes()), "{text:?}");
    }
    for text in [
        "",
        "[core]\n\tbare = false\n\tlogallrefupdates = true\n",
        "[extensions]\n\tworktreeConfig = true\n",
        "[extensions]\n\tWorktreeConfig=true\n",
    ] {
        assert!(!walk::names_another_tree(text.as_bytes()), "{text:?}");
    }
}
