//! Unit tests of the guard record: its text, the sets built from live worktrees and
//! what a new record drops, and which answers about an input count as its absence.

use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};

use super::*;
use crate::config;

fn digest(seed: char) -> String {
    seed.to_string().repeat(64)
}

fn sample() -> Record {
    let mut sets = Sets::default();
    let main = Path::new("/work/main");
    let topic = Path::new("/work/topic");
    sets.add(Section::Accepted, "relkit.toml", &digest('b'), main);
    sets.add(Section::Accepted, "relkit.toml", &digest('a'), topic);
    sets.add(Section::Accepted, ".betterleaks.toml", ABSENT, main);
    sets.add(Section::Legacy, ".github/relkit.pyz", &digest('c'), topic);
    sets.record(&digest('d'), &digest('e'))
}

#[test]
fn a_record_is_written_in_one_order_and_reads_back_as_itself() {
    let record = sample();
    let text = record.to_text();
    assert_eq!(
        text,
        format!(
            "# The native release-kit guard: the reviewed copies beside this file and, for\n\
             # each guarded input, every digest a live worktree carried when it was reviewed.\n\
             format = 1\ntemplate = 1\nwrapper = \"{d}\"\npin = \"{e}\"\n\n\
             [accepted]\n\".betterleaks.toml\" = [\"absent\"]\n\
             \"relkit.toml\" = [\"{a}\", \"{b}\"]\n\n\
             [legacy]\n\".github/relkit.pyz\" = [\"{c}\"]\n",
            a = digest('a'),
            b = digest('b'),
            c = digest('c'),
            d = digest('d'),
            e = digest('e'),
        )
    );
    assert!(text.is_ascii() && !text.contains('\r'));
    assert_eq!(parse(text.as_bytes()), Ok(record));
    // Without a zipapp tree there is no [legacy] section.
    let mut sets = Sets::default();
    sets.add(
        Section::Accepted,
        "relkit.toml",
        &digest('a'),
        Path::new("/w"),
    );
    let text = sets.record(&digest('d'), &digest('e')).to_text();
    assert!(!text.contains("[legacy]"), "{text}");
}

#[test]
fn any_input_name_survives_the_written_record() {
    let mut sets = Sets::default();
    for name in [
        "dir/\"quoted\".toml",
        "back\\slash.toml",
        "tab\tand\u{1}control.toml",
        "\u{e9}t\u{e9}.toml",
    ] {
        sets.add(Section::Accepted, name, &digest('a'), Path::new("/w"));
    }
    let record = sets.record(&digest('d'), &digest('e'));
    let read = parse(record.to_text().as_bytes()).expect("the written record parses");
    assert_eq!(read, record);
    assert_eq!(read.inputs().count(), 4);
}

#[test]
fn a_record_is_read_as_format_1_only() {
    let digest = "a".repeat(64);
    let valid = format!(
        "format = 1\ntemplate = 1\nwrapper = \"{digest}\"\npin = \"{digest}\"\n\n\
         [accepted]\n\"relkit.toml\" = [\"{digest}\"]\n\".betterleaks.toml\" = [\"absent\"]\n\n\
         [legacy]\n\".github/relkit.pyz\" = [\"{digest}\"]\n"
    );
    let record = parse(valid.as_bytes()).expect("valid");
    assert_eq!(
        record.inputs().collect::<Vec<_>>(),
        [
            (Section::Accepted, ".betterleaks.toml"),
            (Section::Accepted, "relkit.toml"),
            (Section::Legacy, ".github/relkit.pyz"),
        ]
    );
    assert_eq!(
        record.set(Section::Legacy, ".github/relkit.pyz"),
        Some(&[digest.clone()][..])
    );
    assert_eq!(record.set(Section::Accepted, ".github/relkit.pyz"), None);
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
    assert_eq!(
        parse(b"format = 1\xff").expect_err("bytes"),
        "it is not UTF-8"
    );
}

#[test]
fn only_a_file_that_is_not_found_is_absent() {
    let found = classify(Ok(b"x".to_vec()), true);
    assert!(matches!(found, State::Entry(ref entry) if *entry == hex_digest(b"x")));
    assert!(matches!(
        classify(Err(Error::from(ErrorKind::NotFound)), true),
        State::Entry(ref entry) if entry == ABSENT
    ));
    assert!(matches!(
        classify(Err(Error::from(ErrorKind::NotFound)), false),
        State::Missing
    ));
    // Every other answer, for an optional input as for a required one, is no absence.
    for kind in [
        ErrorKind::PermissionDenied,
        ErrorKind::IsADirectory,
        ErrorKind::NotADirectory,
        ErrorKind::InvalidData,
        ErrorKind::Other,
    ] {
        for optional in [true, false] {
            let state = classify(Err(Error::from(kind)), optional);
            assert!(
                matches!(state, State::Unexaminable(ref error) if error.kind() == kind),
                "{kind:?}, optional {optional}: {state:?}"
            );
        }
    }
}

/// A directory on the secret policy's path that denies access: the file's metadata
/// cannot be read, which is no absence.
#[cfg(unix)]
#[test]
fn an_optional_input_behind_a_directory_that_denies_access_cannot_be_examined() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().expect("directory");
    let root = directory.path();
    std::fs::write(
        root.join("relkit.toml"),
        "[exposure]\nbetterleaks_config = \"ci/leaks.toml\"\n",
    )
    .expect("relkit.toml");
    let config = config::load(root).expect("config");
    let ci = root.join("ci");
    std::fs::create_dir(&ci).expect("ci");
    std::fs::set_permissions(&ci, std::fs::Permissions::from_mode(0o000)).expect("mode");
    let denied = std::fs::metadata(ci.join("leaks.toml"));
    std::fs::set_permissions(&ci, std::fs::Permissions::from_mode(0o755)).expect("mode");
    // The condition this test needs: a user the mode binds, not a superuser.
    let error = denied.expect_err("a mode-000 directory denies its files' metadata");
    assert_eq!(error.kind(), ErrorKind::PermissionDenied);
    std::fs::set_permissions(&ci, std::fs::Permissions::from_mode(0o000)).expect("mode");
    let observed = observe(root, &config, Layout::Neither);
    std::fs::set_permissions(&ci, std::fs::Permissions::from_mode(0o755)).expect("mode");
    let (input, state) = &observed[1];
    assert_eq!(input.path, "ci/leaks.toml");
    assert!(
        matches!(state, State::Unexaminable(error) if error.kind() == ErrorKind::PermissionDenied),
        "{state:?}"
    );
}

#[test]
fn the_inputs_of_each_layout() {
    let directory = tempfile::tempdir().expect("directory");
    std::fs::write(
        directory.path().join("relkit.toml"),
        "[exposure]\nbetterleaks_config = \"ci/leaks.toml\"\n\n[release]\n\
         version_file = \"VERSION\"\nversion_pattern = '^([0-9.]+)$'\nassets = []\n\
         checks = [[\"make\", \"check\"]]\nsmoke = [[\"make\", \"smoke\"]]\n\
         smoke_platforms = [\"linux\"]\nworkflow = \".github/workflows/release.yml\"\n\
         repository = \"o/r\"\nrequired_jobs = [\"b\"]\n",
    )
    .expect("relkit.toml");
    let config = config::load(directory.path()).expect("config");
    let shown = |layout| {
        inputs(&config, layout)
            .into_iter()
            .map(|input| (input.path, input.section, input.optional))
            .collect::<Vec<_>>()
    };
    let common = [
        ("relkit.toml", Section::Accepted, false),
        ("ci/leaks.toml", Section::Accepted, true),
        (".github/workflows/release.yml", Section::Accepted, false),
    ]
    .map(|(path, section, optional)| (path.to_owned(), section, optional));
    let with = |extra: &[(&str, Section)]| {
        let mut all = common.to_vec();
        all.extend(
            extra
                .iter()
                .map(|(path, section)| ((*path).to_owned(), *section, false)),
        );
        all
    };
    assert_eq!(
        shown(Layout::Pin),
        with(&[
            (".github/relkit.pin", Section::Accepted),
            (".github/relkit", Section::Accepted),
            (".github/relkit.ps1", Section::Accepted),
        ])
    );
    assert_eq!(
        shown(Layout::Zipapp),
        with(&[(".github/relkit.pyz", Section::Legacy)])
    );
    assert_eq!(shown(Layout::Neither), common.to_vec());
}

#[test]
fn a_new_record_lists_each_added_digest_with_its_worktrees_and_each_dropped_one() {
    let previous = sample();
    let mut sets = Sets::default();
    let (main, topic, third) = (
        Path::new("/work/main"),
        Path::new("/work/topic"),
        Path::new("/work/third"),
    );
    // relkit.toml: b is still carried, by two worktrees now; a is gone; f is new.
    sets.add(Section::Accepted, "relkit.toml", &digest('b'), main);
    sets.add(Section::Accepted, "relkit.toml", &digest('b'), third);
    sets.add(Section::Accepted, "relkit.toml", &digest('f'), topic);
    // The same worktree carrying a digest twice is one carrier.
    sets.add(Section::Accepted, "relkit.toml", &digest('f'), topic);
    sets.add(Section::Accepted, ".betterleaks.toml", ABSENT, main);
    // No tree is on the zipapp layout any more: [legacy] is thinned away.
    assert_eq!(
        sets.changes(Some(&previous)),
        [
            Change::Added {
                section: Section::Accepted,
                input: "relkit.toml".into(),
                digest: digest('f'),
                worktrees: vec![topic.to_path_buf()],
            },
            Change::Dropped {
                section: Section::Accepted,
                input: "relkit.toml".into(),
                digest: digest('a'),
            },
            Change::Dropped {
                section: Section::Legacy,
                input: ".github/relkit.pyz".into(),
                digest: digest('c'),
            },
        ]
    );
    let record = sets.record(&digest('d'), &digest('e'));
    assert_eq!(
        record.set(Section::Accepted, "relkit.toml"),
        Some(&[digest('b'), digest('f')][..])
    );
    assert_eq!(record.set(Section::Legacy, ".github/relkit.pyz"), None);
    // Without a previous record every digest is added, with every carrier.
    let first = sets.changes(None);
    assert_eq!(first.len(), 3);
    assert!(first.contains(&Change::Added {
        section: Section::Accepted,
        input: "relkit.toml".into(),
        digest: digest('b'),
        worktrees: vec![main.to_path_buf(), third.to_path_buf()],
    }));
    // The same sets again change nothing.
    assert_eq!(sets.changes(Some(&record)), []);
}

#[test]
fn an_input_the_record_cannot_hold_refuses_the_worktree_by_name() {
    let worktree = Path::new("/work/main");
    let input = |path: &str, optional: bool| Input {
        path: path.to_owned(),
        section: Section::Accepted,
        optional,
    };
    let refused = |observed: Vec<(Input, State)>, tracked: bool| {
        Sets::default()
            .take(worktree, observed, |_| Ok(tracked))
            .expect_err("refused")
    };
    let error = refused(vec![(input("relkit.toml", false), State::Missing)], false);
    assert!(error.starts_with("relkit.toml is missing from "), "{error}");
    let error = refused(
        vec![(
            input(".betterleaks.toml", true),
            State::Unexaminable(Error::from(ErrorKind::PermissionDenied)),
        )],
        false,
    );
    assert!(error.starts_with(".betterleaks.toml in "), "{error}");
    assert!(error.contains(" cannot be examined: "), "{error}");
    // An absent optional input Git tracks was deleted from the worktree: not absent.
    let absent = || {
        (
            input(".betterleaks.toml", true),
            State::Entry(ABSENT.into()),
        )
    };
    let error = refused(vec![absent()], true);
    assert!(
        error.starts_with(".betterleaks.toml is tracked in "),
        "{error}"
    );
    let mut sets = Sets::default();
    sets.take(worktree, vec![absent()], |_| Ok(false))
        .expect("untracked and absent");
    assert_eq!(
        sets.record(&digest('d'), &digest('e'))
            .set(Section::Accepted, ".betterleaks.toml"),
        Some(&[ABSENT.to_owned()][..])
    );
}

#[test]
fn the_live_worktrees_are_every_listed_one_but_bare_and_prunable() {
    let listed = b"worktree /repo/bare\0bare\0\0\
                   worktree /repo/main\0HEAD 1111111111111111111111111111111111111111\0\
                   branch refs/heads/main\0\0\
                   worktree /repo/locked\0HEAD 2222222222222222222222222222222222222222\0\
                   detached\0locked on a removable disk\0\0\
                   worktree /repo/gone\0HEAD 3333333333333333333333333333333333333333\0\
                   branch refs/heads/gone\0prunable gitdir file points to non-existent location\0\0";
    assert_eq!(
        live_worktrees(listed),
        [PathBuf::from("/repo/main"), PathBuf::from("/repo/locked")]
    );
    assert_eq!(live_worktrees(b""), Vec::<PathBuf>::new());
}

struct Repository {
    _directory: tempfile::TempDir,
    base: PathBuf,
    root: PathBuf,
}

impl Repository {
    /// A repository whose one commit is on the pin layout.
    fn new() -> Repository {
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
        // A linked worktree's files are checked out; with the core.autocrlf = true a
        // hosted Windows runner sets for the system, they would end in CRLF where the
        // main tree's, written here, end in LF, and the trees would carry two inputs.
        repository.git(&["config", "core.autocrlf", "false"]);
        repository.write(&repository.root, "relkit.toml", "[exposure]\n");
        repository.write(&repository.root, pin::PIN_PATH, "format 1\n");
        repository.write(&repository.root, SH_WRAPPER_PATH, "#!/bin/sh\n");
        repository.write(&repository.root, PS1_WRAPPER_PATH, "# ps1\n");
        repository.commit("build: run relkit from the pin");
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

    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&[
            "-c",
            "user.name=Example",
            "-c",
            "user.email=example@example.invalid",
            "commit",
            "-q",
            "-m",
            message,
        ]);
    }

    fn write(&self, tree: &Path, relative: &str, text: &str) {
        let path = repository_path(tree, relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("directories");
        std::fs::write(path, text).expect("write");
    }

    /// A linked worktree `name` beside the main one, on a new branch.
    fn linked(&self, name: &str) -> PathBuf {
        let path = self.base.join(name);
        self.git(&["worktree", "add", "-q", "-b", name, &path.to_string_lossy()]);
        path
    }

    fn digest(tree: &Path, relative: &str) -> String {
        hex_digest(&std::fs::read(repository_path(tree, relative)).expect("input"))
    }
}

#[test]
fn the_sets_are_built_from_every_live_worktree_on_either_layout() {
    let repository = Repository::new();
    let main = repository.root.clone();
    // A worktree on another relkit.toml.
    let topic = repository.linked("topic");
    repository.write(&topic, "relkit.toml", "[exposure]\nexclude = []\n");
    // A branch from before the move: the zipapp and no pin.
    let old = repository.linked("old");
    for relative in [pin::PIN_PATH, SH_WRAPPER_PATH, PS1_WRAPPER_PATH] {
        std::fs::remove_file(repository_path(&old, relative)).expect("remove");
    }
    repository.write(&old, pin::ZIPAPP_PATH, "projection");
    // A worktree on neither layout, and one whose directory is gone.
    let bare = repository.linked("plain");
    std::fs::remove_file(repository_path(&bare, pin::PIN_PATH)).expect("remove");
    let gone = repository.linked("gone");
    std::fs::remove_dir_all(&gone).expect("remove");

    let built = build(&repository.root, &Cancel::new()).expect("built");
    let canonical = |path: &Path| dunce::canonicalize(path).expect("canonical");
    let skipped: Vec<(PathBuf, String)> = built
        .skipped
        .iter()
        .map(|(path, why)| (canonical(path), why.clone()))
        .collect();
    assert_eq!(
        skipped,
        [(
            canonical(&bare),
            "it has neither .github/relkit.pin nor .github/relkit.pyz".to_owned()
        )]
    );
    let record = built.sets.record(&digest('d'), &digest('e'));
    let mut relkit_toml = [
        Repository::digest(&main, "relkit.toml"),
        Repository::digest(&topic, "relkit.toml"),
    ];
    relkit_toml.sort();
    assert_eq!(
        record.set(Section::Accepted, "relkit.toml"),
        Some(&relkit_toml[..])
    );
    assert_eq!(
        record.set(Section::Accepted, ".betterleaks.toml"),
        Some(&[ABSENT.to_owned()][..])
    );
    assert_eq!(
        record.set(Section::Accepted, pin::PIN_PATH),
        Some(&[Repository::digest(&main, pin::PIN_PATH)][..])
    );
    assert_eq!(
        record.set(Section::Legacy, pin::ZIPAPP_PATH),
        Some(&[Repository::digest(&old, pin::ZIPAPP_PATH)][..])
    );
    assert_eq!(record.inputs().count(), 6);
    // Each added digest names the worktrees that carry it.
    let carriers = built
        .sets
        .changes(None)
        .into_iter()
        .find_map(|change| match change {
            Change::Added {
                input, worktrees, ..
            } if input == ".betterleaks.toml" => Some(worktrees),
            _ => None,
        })
        .expect("the secret policy's set");
    let mut carriers: Vec<PathBuf> = carriers.iter().map(|path| canonical(path)).collect();
    carriers.sort();
    let mut expected = vec![canonical(&main), canonical(&topic), canonical(&old)];
    expected.sort();
    assert_eq!(carriers, expected);
}

#[test]
fn the_worktrees_are_spelled_as_the_resolved_tree_a_command_runs_in() {
    // Git lists worktrees with `/` on Windows, where relkit spells the tree it runs in
    // with `\`: a plan that names both must name one worktree one way.
    let repository = Repository::new();
    let topic = repository.linked("topic");
    let built = build(&repository.root, &Cancel::new()).expect("built");
    let carriers = built.sets.carriers(Section::Accepted, "relkit.toml");
    assert_eq!(carriers.len(), 1, "both trees carry one relkit.toml");
    let mut spelled: Vec<String> = carriers[0]
        .1
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    spelled.sort();
    let mut expected: Vec<String> = [&repository.root, &topic]
        .iter()
        .map(|path| crate::owner::resolve(path).to_string_lossy().into_owned())
        .collect();
    expected.sort();
    assert_eq!(spelled, expected);
}

#[test]
fn an_optional_input_git_tracks_but_the_worktree_lacks_is_not_recorded_absent() {
    let repository = Repository::new();
    repository.write(&repository.root, ".betterleaks.toml", "title = \"x\"\n");
    repository.commit("ci: add the secret policy");
    std::fs::remove_file(repository.root.join(".betterleaks.toml")).expect("remove");
    let error = build(&repository.root, &Cancel::new()).expect_err("refused");
    assert!(
        error.starts_with(".betterleaks.toml is tracked in "),
        "{error}"
    );
    // Removed from the index too, it is absent.
    repository.git(&["rm", "-q", "--cached", "--", ".betterleaks.toml"]);
    let built = build(&repository.root, &Cancel::new()).expect("built");
    assert_eq!(
        built
            .sets
            .record(&digest('d'), &digest('e'))
            .set(Section::Accepted, ".betterleaks.toml"),
        Some(&[ABSENT.to_owned()][..])
    );
}
