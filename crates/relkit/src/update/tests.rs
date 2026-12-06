//! Unit tests of `relkit update` for what a case cannot isolate: the plan's bytes and
//! fingerprint, the sets a version update writes against a drifted input, the restore
//! after a failed candidate, the withdrawn flags, and the readers of what Git and a
//! release print.

use std::path::{Path, PathBuf};

use super::*;
use crate::guard::record::{self, Section, Sets};

fn digest(character: char) -> String {
    character.to_string().repeat(64)
}

/// A plan of fixed parts, as a version update from 1.0.0 to 1.1.0 makes it.
fn fixed_plan() -> Value {
    let release = Release {
        version: "1.1.0".to_owned(),
        url: "https://github.com/example/release-kit/releases/download/v1.1.0".to_owned(),
        source: DOWNLOAD_URL.to_owned(),
    };
    let assets = [Asset {
        target: "x86_64-unknown-linux-gnu".to_owned(),
        file: "relkit-x86_64-unknown-linux-gnu.tar.gz".to_owned(),
        size: 42,
        sha256: digest('c'),
    }];
    let files = [TreeFile {
        path: pin::PIN_PATH,
        bytes: b"pin".to_vec(),
        executable: false,
        before: Some(digest('a')),
        after: digest('b'),
        action: "write",
    }];
    let repinned = [Repinned {
        input: pin::PIN_PATH.to_owned(),
        added: vec![(digest('b'), vec![PathBuf::from("/tree")])],
        dropped: vec![digest('a')],
    }];
    let old = digest('a');
    plan_json(&PlanParts {
        root: Path::new("/tree"),
        mode: Mode::Version,
        pinned: ("1.0.0", &old),
        release: &release,
        assets: &assets,
        files: &files,
        repinned: &repinned,
        guard: None,
    })
}

/// `value` with every object's keys inserted in the reverse order.
fn reversed(value: &Value) -> Value {
    match value {
        Value::Object(object) => {
            let mut keys: Vec<&String> = object.keys().collect();
            keys.reverse();
            Value::Object(
                keys.into_iter()
                    .map(|key| (key.clone(), reversed(&object[key])))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.iter().map(reversed).collect()),
        other => other.clone(),
    }
}

#[test]
fn the_plan_is_compact_json_with_sorted_keys_and_its_hash_is_that_texts_digest() {
    let (a, b, c) = (digest('a'), digest('b'), digest('c'));
    // Written out by hand from the documented form: sorted keys, no spaces.
    let expected = format!(
        "{{\"files\":[{{\"action\":\"write\",\"after_sha256\":\"{b}\",\"before_sha256\":\"{a}\",\
         \"mode\":\"100644\",\"path\":\".github/relkit.pin\"}}],\"guard\":null,\
         \"mode\":\"version\",\"pinned\":{{\"sha256\":\"{a}\",\"version\":\"1.0.0\"}},\
         \"release\":{{\"assets\":[{{\"file\":\"relkit-x86_64-unknown-linux-gnu.tar.gz\",\
         \"sha256\":\"{c}\",\"size\":42,\"target\":\"x86_64-unknown-linux-gnu\"}}],\
         \"source\":\"RELKIT_DOWNLOAD_URL\",\
         \"url\":\"https://github.com/example/release-kit/releases/download/v1.1.0\",\
         \"version\":\"1.1.0\"}},\"repinned\":[{{\"added\":[{{\"digest\":\"{b}\",\
         \"worktrees\":[\"/tree\"]}}],\"dropped\":[\"{a}\"],\"input\":\".github/relkit.pin\"}}],\
         \"root\":\"/tree\",\"schema\":1,\"tool_version\":\"{VERSION}\"}}"
    );
    let plan = fixed_plan();
    assert_eq!(canonical::dumps(&plan), expected);
    let independent: String = Sha256::digest(expected.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(canonical::fingerprint(&plan), independent);
    // Another run makes the same bytes, and the order the keys were made in is not part
    // of them.
    assert_eq!(canonical::dumps(&fixed_plan()), expected);
    assert_eq!(canonical::fingerprint(&reversed(&plan)), independent);
    // Any change of a planned digest is a different plan.
    let mut changed = plan.clone();
    changed["release"]["assets"][0]["sha256"] = digest('d').into();
    assert_ne!(canonical::fingerprint(&changed), independent);
}

fn previous_record(pin: &str, policy: &str, wrapper: &str) -> record::Record {
    record::parse(
        format!(
            "format = 1\ntemplate = 1\nwrapper = \"{wrapper}\"\npin = \"{pin}\"\n\n[accepted]\n\
             \".github/relkit.pin\" = [\"{pin}\"]\n\"relkit.toml\" = [\"{policy}\"]\n"
        )
        .as_bytes(),
    )
    .expect("a record")
}

#[test]
fn a_version_update_re_pins_only_the_pin_it_writes_and_names_the_drifted_policy() {
    let (old_pin, new_pin) = (digest('a'), digest('b'));
    let (reviewed, edited, wrapper) = (digest('c'), digest('d'), digest('e'));
    let main = Path::new("/work/main");
    let second = Path::new("/work/second");
    let previous = previous_record(&old_pin, &reviewed, &wrapper);

    // The tree being updated carries an edited policy no review accepted; another live
    // worktree still carries the reviewed policy and the old pin.
    let mut sets = Sets::default();
    sets.add(Section::Accepted, pin::PIN_PATH, &old_pin, main);
    sets.add(Section::Accepted, "relkit.toml", &edited, main);
    sets.add(Section::Accepted, pin::PIN_PATH, &old_pin, second);
    sets.add(Section::Accepted, "relkit.toml", &reviewed, second);
    sets.replace(Section::Accepted, pin::PIN_PATH, main, &new_pin);

    let record = sets.record(&wrapper, &new_pin);
    assert_eq!(
        record.set(Section::Accepted, pin::PIN_PATH),
        Some(&[old_pin.clone(), new_pin.clone()][..]),
        "the other worktree's pin stays accepted beside the new one"
    );
    assert_eq!(
        record.set(Section::Accepted, "relkit.toml"),
        Some(&[reviewed.clone(), edited.clone()][..])
    );

    let changes = sets.changes(Some(&previous));
    let written = vec![(pin::PIN_PATH.to_owned(), new_pin.clone())];
    assert_eq!(
        drifted(&changes, &written),
        vec![(
            "relkit.toml".to_owned(),
            edited.clone(),
            vec![main.to_path_buf()]
        )]
    );
    let inputs: Vec<String> = repinned(&changes)
        .into_iter()
        .map(|entry| entry.input)
        .collect();
    assert_eq!(inputs, [pin::PIN_PATH, "relkit.toml"]);

    // With the tree's policy reviewed again, only the pin it writes is new.
    let mut reviewed_sets = Sets::default();
    reviewed_sets.add(Section::Accepted, pin::PIN_PATH, &old_pin, main);
    reviewed_sets.add(Section::Accepted, "relkit.toml", &reviewed, main);
    reviewed_sets.replace(Section::Accepted, pin::PIN_PATH, main, &new_pin);
    let changes = reviewed_sets.changes(Some(&previous));
    assert_eq!(drifted(&changes, &written), Vec::new());
    assert_eq!(
        repinned(&changes),
        vec![Repinned {
            input: pin::PIN_PATH.to_owned(),
            added: vec![(new_pin.clone(), vec![main.to_path_buf()])],
            dropped: vec![old_pin.clone()],
        }],
        "no live worktree carries the old pin any more, so it leaves the set"
    );
}

#[test]
fn an_input_that_only_loses_digests_is_not_re_pinned() {
    let changes = [Change::Dropped {
        section: Section::Accepted,
        input: "relkit.toml".to_owned(),
        digest: digest('a'),
    }];
    assert!(repinned(&changes).is_empty());
    assert!(drifted(&changes, &[]).is_empty());
}

struct Repository {
    _directory: tempfile::TempDir,
    root: PathBuf,
}

impl Repository {
    fn new() -> Repository {
        let directory = tempfile::tempdir().expect("directory");
        let root = dunce::canonicalize(directory.path()).expect("canonical");
        let repository = Repository {
            _directory: directory,
            root,
        };
        repository.git(&["init", "-q", "-b", "main"]);
        repository.git(&["config", "core.autocrlf", "false"]);
        repository
    }

    fn git(&self, arguments: &[&str]) -> String {
        let output = git::run(&self.root, arguments, None, &Cancel::new()).expect("git");
        assert!(
            output.success(),
            "git {arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn write(&self, relative: &str, text: &str) {
        let path = path_in(&self.root, relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("directories");
        std::fs::write(path, text).expect("write");
    }

    fn read(&self, relative: &str) -> Option<String> {
        std::fs::read_to_string(path_in(&self.root, relative)).ok()
    }
}

#[test]
fn a_restore_puts_written_paths_back_from_head_and_removes_created_ones() {
    let repository = Repository::new();
    repository.write(pin::PIN_PATH, "old pin\n");
    repository.write(".github/relkit", "old sh\n");
    repository.write("README.md", "# Example\n");
    repository.git(&["add", "-A"]);
    repository.git(&[
        "-c",
        "user.name=Example",
        "-c",
        "user.email=example@example.invalid",
        "commit",
        "-q",
        "--no-verify",
        "-m",
        "build: pin relkit",
    ]);
    let head_modes = repository.git(&["ls-files", "-s"]);

    // What an update writes and stages before its candidate fails.
    repository.write(pin::PIN_PATH, "new pin\n");
    repository.write(".github/relkit", "new sh\n");
    repository.write(".gitattributes", "/.github/relkit text eol=lf\n");
    repository.git(&["add", "--chmod=+x", "--", ".github/relkit"]);
    repository.git(&["add", "--", pin::PIN_PATH, ".gitattributes"]);
    assert_ne!(repository.git(&["status", "--porcelain"]), "");

    let written = Written {
        existing: vec![pin::PIN_PATH, ".github/relkit"],
        created: vec![".gitattributes"],
    };
    restore(&repository.root, &written, &Cancel::new()).expect("restored");

    assert_eq!(repository.read(pin::PIN_PATH).as_deref(), Some("old pin\n"));
    assert_eq!(
        repository.read(".github/relkit").as_deref(),
        Some("old sh\n")
    );
    assert_eq!(repository.read(".gitattributes"), None);
    assert_eq!(repository.read("README.md").as_deref(), Some("# Example\n"));
    assert_eq!(
        repository.git(&["status", "--porcelain", "--untracked-files=all"]),
        "",
        "index and worktree are HEAD's again, and nothing is left untracked"
    );
    assert_eq!(repository.git(&["ls-files", "-s"]), head_modes);

    // A restore that found nothing to remove, as after a failure before anything was
    // created, still succeeds.
    restore(&repository.root, &written, &Cancel::new()).expect("restored again");
}

#[test]
fn each_withdrawn_flag_names_what_replaced_it() {
    let cases: [(Withdrawn, &[&str]); 5] = [
        (
            Withdrawn::Rollback,
            &[
                "git restore --source=HEAD --staged --worktree",
                "git revert",
                // The restore leaves a move's hooks and its removed zipapp as they are.
                "a move from the zipapp layout also replaced the hooks, so undo it as \
                 docs/updates.md describes under \"Restoring a tree moved to the native \
                 build\"",
            ],
        ),
        (
            Withdrawn::PruneBackups,
            &["keeps no backups", "relkit-update-*"],
        ),
        (Withdrawn::Repository, &["RELKIT_DOWNLOAD_URL", "--release"]),
        (Withdrawn::Artifact, &["RELKIT_DOWNLOAD_URL", "sha256.sum"]),
        (Withdrawn::Sha256, &["RELKIT_DOWNLOAD_URL", "sha256.sum"]),
    ];
    for (flag, named) in cases {
        let message = withdrawn_message(&[flag]);
        assert!(
            message.starts_with(&format!("{} is withdrawn: ", flag.flag())),
            "{message}"
        );
        for text in named {
            assert!(message.contains(text), "{flag:?}: {message}");
        }
    }
    let both = withdrawn_message(&[Withdrawn::Artifact, Withdrawn::Sha256]);
    assert!(both.contains("--artifact is withdrawn") && both.contains("; --sha256 is withdrawn"));
}

#[test]
fn sha256_sum_gives_the_relkit_archives_in_its_order_and_refuses_a_bad_line() {
    let (a, b, c) = (digest('a'), digest('b'), digest('c'));
    let sums = format!(
        "{a} *relkit-x86_64-pc-windows-msvc.zip\r\n{b}  relkit-aarch64-apple-darwin.tar.gz\n\
         {c} *relkit-installer.sh\n\n{c} *source.tar.gz\n"
    );
    assert_eq!(
        archives(&sums).expect("archives"),
        vec![
            (a.clone(), "relkit-x86_64-pc-windows-msvc.zip".to_owned()),
            (b.clone(), "relkit-aarch64-apple-darwin.tar.gz".to_owned()),
        ]
    );
    assert_eq!(target_of("relkit-installer.sh"), None);
    assert_eq!(
        target_of("relkit-x86_64-unknown-linux-gnu.tar.gz"),
        Some("x86_64-unknown-linux-gnu")
    );
    assert!(archives(&format!("{c} *source.tar.gz\n")).is_err());
    assert!(archives("not-a-digest *relkit-x.zip\n").is_err());
    assert!(archives(&format!("{a}\n")).is_err());
}

#[test]
fn sha256_sum_in_the_form_dist_writes_gives_every_archive_of_the_release() {
    // dist writes one `<digest> *<file>` line per checksum of the merged manifests,
    // each ended by a line feed, and one more empty line after the last; a source
    // tarball is listed beside the archives, its installers are not.
    let (a, b, c, d, e, s) = (
        digest('1'),
        digest('2'),
        digest('3'),
        digest('4'),
        digest('5'),
        digest('6'),
    );
    let sums = format!(
        "{a} *relkit-aarch64-apple-darwin.tar.gz\n{b} *relkit-aarch64-unknown-linux-gnu.tar.gz\n\
         {c} *relkit-x86_64-apple-darwin.tar.gz\n{d} *relkit-x86_64-pc-windows-msvc.zip\n\
         {e} *relkit-x86_64-unknown-linux-gnu.tar.gz\n{s} *source.tar.gz\n\n"
    );
    assert_eq!(
        archives(&sums).expect("archives"),
        vec![
            (a, "relkit-aarch64-apple-darwin.tar.gz".to_owned()),
            (b, "relkit-aarch64-unknown-linux-gnu.tar.gz".to_owned()),
            (c, "relkit-x86_64-apple-darwin.tar.gz".to_owned()),
            (d, "relkit-x86_64-pc-windows-msvc.zip".to_owned()),
            (e, "relkit-x86_64-unknown-linux-gnu.tar.gz".to_owned()),
        ]
    );
}

#[test]
fn the_release_tag_and_its_source() {
    assert_eq!(parse_release("v1.2.3"), Ok("1.2.3".to_owned()));
    assert_eq!(parse_release("1.0.0-pilot"), Ok("1.0.0-pilot".to_owned()));
    assert!(parse_release("latest").is_err());
    assert!(parse_release("v1.2").is_err());

    assert_eq!(
        latest_tag("https://github.com/example/release-kit/releases/tag/v1.4.0"),
        Some("v1.4.0".to_owned())
    );
    assert_eq!(
        latest_tag("https://github.com/example/release-kit/releases"),
        None
    );
    assert_eq!(
        latest_tag("https://github.com/example/release-kit/releases/tag/"),
        None
    );

    let pinned = "https://example.invalid/release-kit/releases/download/v1.0.0";
    let from_build = Source::new("https://github.com/example/release-kit.git/", pinned, None);
    assert_eq!(
        from_build.canonical("v1.1.0"),
        Ok("https://github.com/example/release-kit/releases/download/v1.1.0".to_owned())
    );
    let from_pin = Source::new("", pinned, Some("http://127.0.0.1:1/".to_owned()));
    assert_eq!(
        from_pin.canonical("v1.1.0"),
        Ok("https://example.invalid/release-kit/releases/download/v1.1.0".to_owned())
    );
    assert_eq!(from_pin.base("v1.1.0"), "http://127.0.0.1:1");
    // The mirror is named by its variable, never by its value.
    let mirrored = Source::new(
        "",
        pinned,
        Some(format!("https://user:{}@mirror.example.invalid", "secret")),
    );
    assert_eq!(mirrored.shown("v1.1.0"), DOWNLOAD_URL);
    assert!(
        Source::new("", "https://example.invalid/relkit", None)
            .canonical("v1.1.0")
            .is_err()
    );
    // A first pin has no url of a pin at all, so the refusal speaks of the tree's pin as
    // one it may lack.
    assert_eq!(
        Source::new("", "", None).canonical("v1.1.0"),
        Err(refused(format!(
            "the release's address cannot be told: this build names no repository and the \
             tree has no {} whose url is a release's download address",
            pin::PIN_PATH
        )))
    );
}

#[test]
fn what_git_prints_about_changes_and_modes_is_read_by_path() {
    let status = b" M relkit.toml\0R  new.txt\0old.txt\0A  added.txt\0";
    assert_eq!(
        changed_paths(status),
        ["relkit.toml", "new.txt", "added.txt"]
    );
    let listed = b"100755 0123456789abcdef0123456789abcdef01234567 0\t.github/relkit\0\
                   100644 0123456789abcdef0123456789abcdef01234567 0\t.github/relkit.pin\0";
    assert_eq!(
        index_modes(listed),
        vec![
            (".github/relkit".to_owned(), "100755".to_owned()),
            (".github/relkit.pin".to_owned(), "100644".to_owned()),
        ]
    );
}

#[test]
fn the_candidate_audit_passes_only_with_exit_0_status_ok_and_its_own_version() {
    let envelope = |status: &str, version: &str| {
        format!(
            "{{\"tool_version\": \"{version}\", \"command\": [\"audit\"], \"status\": \
             \"{status}\", \"errors\": [{{\"code\": \"check_failed\", \"message\": \"a finding\"}}]}}"
        )
    };
    assert_eq!(
        audit_verdict(envelope("ok", "1.1.0").as_bytes(), 0, "1.1.0"),
        Ok(())
    );
    let failed = audit_verdict(envelope("failed", "1.1.0").as_bytes(), 1, "1.1.0")
        .expect_err("a failed audit");
    assert!(failed.contains("exited 1 (failed): a finding"), "{failed}");
    assert!(audit_verdict(envelope("ok", "1.0.0").as_bytes(), 0, "1.1.0").is_err());
    assert!(audit_verdict(envelope("ok", "1.1.0").as_bytes(), 1, "1.1.0").is_err());
    assert!(audit_verdict(b"not json", 0, "1.1.0").is_err());
}

#[test]
fn a_written_pin_reads_back_as_the_same_pin() {
    let pin = Pin {
        version: "1.1.0".to_owned(),
        url: "https://github.com/example/release-kit/releases/download/v1.1.0".to_owned(),
        assets: vec![Asset {
            target: "x86_64-pc-windows-msvc".to_owned(),
            file: "relkit-x86_64-pc-windows-msvc.zip".to_owned(),
            size: 7,
            sha256: digest('a'),
        }],
    };
    let text = pin.to_text();
    assert!(text.is_ascii() && !text.contains('\r') && text.ends_with('\n'));
    assert_eq!(pin::parse(text.as_bytes()), Ok(pin));
}

#[test]
fn the_written_paths_are_split_by_whether_head_has_them() {
    let file = |path: &'static str, action: &'static str| TreeFile {
        path,
        bytes: Vec::new(),
        executable: false,
        before: None,
        after: digest('a'),
        action,
    };
    let written = Written::of(&[
        file(pin::PIN_PATH, "write"),
        file(".github/relkit", "mode"),
        file(".gitattributes", "create"),
    ]);
    assert_eq!(written.existing, [pin::PIN_PATH, ".github/relkit"]);
    assert_eq!(written.created, [".gitattributes"]);
}

#[test]
fn sha256_sum_pins_only_the_known_targets_beside_other_relkit_files() {
    let (a, b, c, d) = (digest('a'), digest('b'), digest('c'), digest('d'));
    let sums = format!(
        "{a} *relkit-x86_64-unknown-linux-gnu.tar.gz\n{b} *relkit-npm-package.tar.gz\n\
         {c} *source.tar.gz\n{d} *relkit-x86_64-pc-windows-msvc.zip\n{b} *relkit-.zip\n"
    );
    assert_eq!(
        archives(&sums).expect("archives"),
        vec![
            (a, "relkit-x86_64-unknown-linux-gnu.tar.gz".to_owned()),
            (d, "relkit-x86_64-pc-windows-msvc.zip".to_owned()),
        ]
    );
    assert_eq!(target_of("relkit-npm-package.tar.gz"), None);
    assert_eq!(target_of("relkit-x86_64-unknown-freebsd.tar.gz"), None);
    // A release that lists no build of a known target has nothing to pin.
    assert!(
        archives(&format!(
            "{b} *relkit-npm-package.tar.gz\n{c} *source.tar.gz\n"
        ))
        .is_err()
    );
}

#[test]
fn a_refresh_in_a_tree_on_the_zipapp_layout_names_the_installation_for_a_damaged_native_guard() {
    let repository = Repository::new();
    repository.write(pin::ZIPAPP_PATH, "zipapp");
    let hooks = repository.root.join(".git").join("hooks");
    let guard = hooks.join(guard::native::DIRECTORY);
    let tree = format!(
        "{} is on the zipapp layout (.github/relkit.pyz and no .github/relkit.pin), and the \
         installed guard is the native one",
        repository.root.display()
    );
    let install = "run `relkit protect install` in a worktree on the pin layout";

    // Neither guard: the zipapp's refresh, as before.
    assert!(
        refresh_on_zipapp(&repository.root)
            .contains("`python .github/relkit.pyz update --refresh-guard`")
    );

    // The record without the pre-push hook: the native guard is installed, its hook gone.
    std::fs::create_dir_all(&guard).expect("guard directory");
    std::fs::write(
        guard.join(guard::native::RECORD),
        format!(
            "format = 1\ntemplate = 1\nwrapper = \"{}\"\npin = \"{}\"\n\n[accepted]\n",
            digest('a'),
            digest('b')
        ),
    )
    .expect("record");
    assert_eq!(
        refresh_on_zipapp(&repository.root),
        format!(
            "{tree}; the native guard has no pre-push hook at {}; {install}",
            hooks.join("pre-push").display()
        )
    );

    // Another script in the hook's place, beside the record.
    std::fs::write(hooks.join("pre-push"), "#!/bin/sh\nexit 0\n").expect("hook");
    assert_eq!(
        refresh_on_zipapp(&repository.root),
        format!(
            "{tree}; the native guard has another pre-push hook at {}, neither its own nor an \
             intact zipapp guard template; release-kit did not write it, so the installation \
             refuses to replace it: move it aside or fold its checks into a compatible \
             dispatcher, then {install}",
            hooks.join("pre-push").display()
        )
    );

    // The native hook beside a record whose copies are missing.
    std::fs::write(hooks.join("pre-push"), guard::native::PRE_PUSH).expect("hook");
    assert_eq!(
        refresh_on_zipapp(&repository.root),
        format!(
            "{tree}; the native guard runs {}, which is missing; {install}",
            guard.join(guard::native::WRAPPER).display()
        )
    );
}

#[test]
fn a_moved_record_beside_a_hook_of_neither_guard_names_the_installation_not_the_restore() {
    let repository = Repository::new();
    repository.write(pin::ZIPAPP_PATH, "zipapp");
    let common = repository.root.join(".git");
    let hooks = common.join("hooks");
    let pre_push = hooks.join("pre-push");
    let record = path_in(&common, MOVE_RECORD);
    std::fs::create_dir_all(record.parent().expect("record directory")).expect("directory");
    std::fs::write(
        &record,
        serde_json::json!({"state": "moved", "written": [pre_push.display().to_string()]})
            .to_string(),
    )
    .expect("move record");
    let guard = hooks.join(guard::native::DIRECTORY);
    std::fs::create_dir_all(&guard).expect("guard directory");
    std::fs::write(
        guard.join(guard::native::RECORD),
        format!(
            "format = 1\ntemplate = 1\nwrapper = \"{}\"\npin = \"{}\"\n\n[accepted]\n",
            digest('a'),
            digest('b')
        ),
    )
    .expect("guard record");
    let cancel = Cancel::new();
    let tree = Tree {
        root: &repository.root,
        common: common.clone(),
        cancel: &cancel,
    };
    let refusal = |tree: &Tree| match preconditions(tree) {
        Err(Stop::Refused(message)) => message,
        other => panic!("not refused: {other:?}"),
    };

    // Another script in the hook's place: the native guard is still installed.
    std::fs::write(&pre_push, "#!/bin/sh\nexit 0\n").expect("hook");
    assert_eq!(
        refusal(&tree),
        format!(
            "{} says a tree was moved to the native build, and the native guard is still \
             installed, but the native guard has another pre-push hook at {}, neither its own \
             nor an intact zipapp guard template; release-kit did not write it, so the \
             installation refuses to replace it: move it aside or fold its checks into a \
             compatible dispatcher, then run `relkit protect install` in a worktree on the pin \
             layout, then run `relkit update` again",
            record.display(),
            pre_push.display()
        )
    );

    // An intact zipapp guard template is the zipapp guard, as a restore leaves it.
    let pins = vec![("relkit.toml".to_owned(), String::new())];
    std::fs::write(&pre_push, guard::hook_content(&pins)).expect("hook");
    let said = refusal(&tree);
    assert!(
        said.contains("as a restore of the move leaves it; once the restore is checked, rename"),
        "{said}"
    );
}

#[test]
fn a_pending_python_update_names_the_tree_its_rollback_runs_in() {
    let repository = Repository::new();
    let common = repository.root.join(".git");
    let cancel = Cancel::new();
    let tree = Tree {
        root: &repository.root,
        common: common.clone(),
        cancel: &cancel,
    };
    let receipt = common.join(PYTHON_RECEIPT);
    let refusal = |tree: &Tree| match preconditions(tree) {
        Err(Stop::Refused(message)) => message,
        other => panic!("not refused: {other:?}"),
    };
    let pending = format!(
        "an update by the Python implementation did not finish: {} is pending; recover it with \
         the release-kit that started it (`python .github/relkit.pyz update --rollback`) in ",
        receipt.display()
    );

    // The Python rollback refuses a receipt of another checkout, so the receipt's tree is
    // named, whichever tree this update runs in.
    let started = "/elsewhere/the-zipapp-tree";
    std::fs::write(
        &receipt,
        serde_json::json!({"state": "pending", "root": started}).to_string(),
    )
    .expect("receipt");
    assert_eq!(
        refusal(&tree),
        format!("{pending}{started}, with that tree on the zipapp layout, before updating")
    );
    // A receipt that names no tree.
    std::fs::write(&receipt, r#"{"state": "pending"}"#).expect("receipt");
    assert_eq!(
        refusal(&tree),
        format!(
            "{pending}the tree it was started in, with that tree on the zipapp layout, before \
             updating"
        )
    );
}

#[test]
fn a_layout_the_request_does_not_fit_is_refused_naming_the_mode_that_applies() {
    let root = Path::new("/work/tree");
    // Without --init only a tree on neither layout is refused, and told of --init.
    assert_eq!(
        layout_refusal(root, Layout::Neither, false),
        Some(format!(
            "{} has neither .github/relkit.pin nor .github/relkit.pyz, so it is not set up for \
             release-kit; pin relkit in it with `relkit update --init`",
            root.display()
        ))
    );
    assert_eq!(layout_refusal(root, Layout::Pin, false), None);
    assert_eq!(layout_refusal(root, Layout::Zipapp, false), None);

    // --init applies only to a tree on neither layout; elsewhere it names the update that
    // does apply.
    assert_eq!(layout_refusal(root, Layout::Neither, true), None);
    assert_eq!(
        layout_refusal(root, Layout::Pin, true),
        Some(format!(
            "{} has .github/relkit.pin already, so --init does not apply; `relkit update` \
             without --init moves the pin to another release or re-pins the guard",
            root.display()
        ))
    );
    assert_eq!(
        layout_refusal(root, Layout::Zipapp, true),
        Some(format!(
            "{} is on the zipapp layout (.github/relkit.pyz and no .github/relkit.pin), so \
             --init does not apply; `relkit update` without --init moves it to the native \
             build",
            root.display()
        ))
    );
}

#[test]
fn a_first_pin_plans_no_earlier_pin_and_its_drift_names_the_first_pin_with_refresh_guard() {
    let release = Release {
        version: "1.1.0".to_owned(),
        url: "https://github.com/example/release-kit/releases/download/v1.1.0".to_owned(),
        source: DOWNLOAD_URL.to_owned(),
    };
    let before = Before::unpinned();
    assert_eq!(before.shown(), "none");
    let plan = plan_json(&PlanParts {
        root: Path::new("/tree"),
        mode: Mode::Init,
        pinned: (&before.version, &before.sha256),
        release: &release,
        assets: &[],
        files: &[],
        repinned: &[],
        guard: None,
    });
    assert_eq!(plan["mode"], "init");
    assert_eq!(
        plan["pinned"],
        serde_json::json!({"version": null, "sha256": null})
    );
    // A version update still names the digest of the pin it replaces.
    assert_eq!(fixed_plan()["pinned"]["sha256"], digest('a'));

    let drifted = [(
        "relkit.toml".to_owned(),
        digest('d'),
        vec![PathBuf::from("/work/tree")],
    )];
    let named = format!("relkit.toml {} in /work/tree", short(&digest('d')));
    assert_eq!(
        drift_refusal(&drifted, "1.1.0", Mode::Init),
        format!(
            "the guard does not accept {named}; a first pin re-pins only the files it writes, \
             so review these, then run `relkit update --release v1.1.0 --init \
             --refresh-guard`, which re-pins them too"
        )
    );
    assert_eq!(
        drift_refusal(&drifted, "1.1.0", Mode::Version),
        format!(
            "the guard does not accept {named}; an update of the version re-pins only the \
             files it writes, so review these, then run `relkit update --release v1.1.0 \
             --refresh-guard`, which re-pins them too"
        )
    );
}

#[test]
fn a_first_pin_needs_the_policy_and_refuses_to_replace_the_zipapp_guard() {
    let repository = Repository::new();
    let common = repository.root.join(".git");
    let cancel = Cancel::new();
    let tree = Tree {
        root: &repository.root,
        common: common.clone(),
        cancel: &cancel,
    };
    let refusal = |tree: &Tree| match init_preconditions(tree) {
        Err(Stop::Refused(message)) => message,
        other => panic!("not refused: {other:?}"),
    };

    // The guard and the candidate's audit read the policy.
    assert!(
        refusal(&tree).starts_with("relkit.toml is missing from "),
        "{}",
        refusal(&tree)
    );
    repository.write("relkit.toml", "[exposure]\n");
    assert_eq!(init_preconditions(&tree), Ok(()));

    // The zipapp guard: replacing it would lose what a move records for its restore.
    let pre_push = common.join("hooks").join("pre-push");
    std::fs::create_dir_all(pre_push.parent().expect("hooks")).expect("hooks directory");
    let pins = vec![("relkit.toml".to_owned(), String::new())];
    std::fs::write(&pre_push, guard::hook_content(&pins)).expect("hook");
    assert_eq!(
        refusal(&tree),
        format!(
            "the guard installed at {} is the zipapp guard, which a first pin would replace \
             with the native one without keeping what a restore needs; move a worktree on the \
             zipapp layout to the native build with `relkit update` there first, which \
             records it, then run `relkit update --init` here again; or, when no worktree is \
             on the zipapp layout any more, move that pre-push hook aside, which leaves the \
             repository unguarded until `relkit update --init` installs the native guard",
            pre_push.display()
        )
    );
    // The way out the refusal names: with that hook moved aside, nothing refuses.
    let aside = common.join("hooks").join("pre-push.zipapp");
    std::fs::rename(&pre_push, &aside).expect("move the hook aside");
    assert_eq!(init_preconditions(&tree), Ok(()));
    std::fs::rename(&aside, &pre_push).expect("put the hook back");

    // The native guard's hook is rewritten as by any installation.
    std::fs::write(&pre_push, guard::native::PRE_PUSH).expect("hook");
    assert_eq!(init_preconditions(&tree), Ok(()));
    // A hook of neither guard is not called the zipapp guard: the installation's own
    // check refuses it, naming it.
    std::fs::write(&pre_push, "#!/bin/sh\nexit 0\n").expect("hook");
    assert_eq!(init_preconditions(&tree), Ok(()));
}
