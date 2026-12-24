//! What the conformance cases cannot isolate: where the configuration is looked for, the
//! exact command lines, the diagnostic's bound and the built-in template's text.

use std::collections::HashMap;

use super::*;

fn lookup(variables: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
    let variables: HashMap<String, OsString> = variables
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).into()))
        .collect();
    move |name: &str| variables.get(name).cloned()
}

#[test]
fn the_configuration_is_looked_for_in_git_cliff_s_order() {
    let root = tempfile::tempdir().expect("a temporary directory");
    let root = root.path();
    let none = lookup(&[]);
    assert_eq!(project_config(root, &none), None);

    std::fs::create_dir(root.join(".config")).expect("a directory");
    std::fs::write(root.join(".config").join("cliff.toml"), "").expect("a template");
    assert_eq!(
        project_config(root, &none),
        Some(root.join(".config/cliff.toml"))
    );
    std::fs::write(root.join(".cliff.toml"), "").expect("a template");
    assert_eq!(project_config(root, &none), Some(root.join(".cliff.toml")));
    std::fs::write(root.join("cliff.toml"), "").expect("a template");
    assert_eq!(project_config(root, &none), Some(root.join("cliff.toml")));

    // A configuration the environment names is git-cliff's to read; an empty one names
    // nothing.
    for name in CLIFF_CONFIG_ENVIRONMENT {
        assert_eq!(project_config(root, lookup(&[(name, "other.toml")])), None);
        assert_eq!(
            project_config(root, lookup(&[(name, "")])),
            Some(root.join("cliff.toml"))
        );
    }
}

#[test]
fn only_the_conventional_profile_without_a_template_uses_the_built_in_one() {
    let root = tempfile::tempdir().expect("a temporary directory");
    let root = root.path();
    let conventional = Changelog {
        profile: Some(ChangelogProfile::ConventionalChangelog),
        generator: Some(crate::config::GeneratorEngine::GitCliff),
        ..Changelog::default()
    };
    let none = lookup(&[]);
    assert!(uses_built_in_template(&conventional, root, &none));
    assert!(!uses_built_in_template(
        &conventional,
        root,
        lookup(&[("GIT_CLIFF_CONFIG_URL", "https://example.invalid/cliff.toml")])
    ));
    let strict = Changelog {
        profile: Some(ChangelogProfile::Strict),
        ..conventional.clone()
    };
    assert!(!uses_built_in_template(&strict, root, &none));
    let undeclared = Changelog {
        profile: None,
        ..conventional.clone()
    };
    assert!(!uses_built_in_template(&undeclared, root, &none));
    std::fs::write(root.join(".cliff.toml"), "").expect("a template");
    assert!(!uses_built_in_template(&conventional, root, &none));
}

fn cliff<'a>(from_tag: &'a str, config: Option<PathBuf>, cancel: &'a Cancel) -> Cliff<'a> {
    Cliff {
        root: Path::new("repository"),
        executable: Path::new("git-cliff"),
        version: "v1.2.3",
        from_tag,
        config,
        cancel,
    }
}

fn strings(arguments: Vec<OsString>) -> Vec<String> {
    arguments
        .into_iter()
        .map(|argument| argument.into_string().expect("UTF-8"))
        .collect()
}

#[test]
fn git_cliff_is_always_asked_offline_and_for_standard_output_only() {
    let cancel = Cancel::new();
    let template = PathBuf::from("repository").join("cliff.toml");
    let shown = template.display().to_string();

    assert_eq!(
        strings(cliff("", None, &cancel).arguments(false)),
        [
            "--tag",
            "v1.2.3",
            "--output",
            "-",
            "--no-exec",
            "--offline",
            "--unreleased"
        ]
    );
    assert_eq!(
        strings(cliff("v1.0.0", Some(template.clone()), &cancel).arguments(true)),
        [
            "--tag",
            "v1.2.3",
            "--output",
            "-",
            "--no-exec",
            "--config",
            shown.as_str(),
            "--offline",
            "--context",
            "--tag-pattern",
            r"^v1\.0\.0$",
            "--skip-tags",
            "$^",
            "--ignore-tags",
            "$^",
            "--",
            "refs/tags/v1.0.0..HEAD",
        ]
    );
    let context = PathBuf::from("work").join("context.json");
    assert_eq!(
        strings(cliff("v1.0.0", Some(template), &cancel).render_arguments(&context)),
        [
            "--from-context",
            context.display().to_string().as_str(),
            "--output",
            "-",
            "--no-exec",
            "--config",
            shown.as_str(),
            "--offline",
        ]
    );
}

#[test]
fn a_diagnostic_loses_its_colours_and_keeps_both_ends_within_its_bound() {
    assert_eq!(
        failure_detail(b"\x1b[31mERROR\x1b[0m cause\n", b"ignored"),
        "ERROR cause"
    );
    // Without text on standard error, standard output is the diagnostic.
    assert_eq!(
        failure_detail(b" \x1b[0m\n\t", b"\x1b[1;33mout\x1b[m\n"),
        "out"
    );
    assert_eq!(failure_detail(b"", b""), "");
    // An escape that is not a colour stays.
    assert_eq!(failure_detail(b"\x1b[2Jx", b""), "\x1b[2Jx");

    let long = format!("cause {} hint", "é".repeat(10_000));
    let bounded = failure_detail(long.as_bytes(), b"");
    assert_eq!(bounded.chars().count(), DIAGNOSTIC_LIMIT);
    assert!(bounded.starts_with("cause "), "{bounded:.20}");
    assert!(bounded.ends_with(" hint"));
    assert!(bounded.contains("\n[... generator output truncated ...]\n"));
}

#[test]
fn the_built_in_template_is_the_example_and_names_the_repository() {
    let example = include_str!("../../../../../examples/changelog/cliff.toml");
    assert!(example.contains(DEFAULT_CLIFF));
    let configuration = built_in_config("example-owner/example-project");
    assert!(
        configuration.ends_with(
            "\n[remote.github]\nowner = \"example-owner\"\nrepo = \"example-project\"\n"
        )
    );
    assert!(configuration.contains(DEFAULT_CLIFF));
}

#[test]
fn a_github_remote_names_its_repository() {
    for (remote, repository) in [
        ("https://github.com/o/r.git", Some("o/r")),
        ("https://user@github.com/o/r", Some("o/r")),
        ("git@github.com:o/r.git/", Some("o/r")),
        ("ssh://git@github.com/o/r.v2", Some("o/r.v2")),
        ("https://example.invalid/o/r.git", None),
        ("https://github.com/o", None),
        ("https://github.com/o/r/extra", None),
    ] {
        assert_eq!(github_remote(remote).as_deref(), repository, "{remote}");
    }
}

#[test]
fn a_review_hint_names_each_merge_and_what_it_hides() {
    let hidden = [
        HiddenChange {
            reason: BREAKING_NOT_MARKED,
            merge_id: "1b10a69aaaaaaaa".into(),
            merge_subject: "feat(io): new storage".into(),
            commits: vec![HiddenCommit {
                id: "56f0f26bbbbbbbb".into(),
                subject: "feat(io)!: drop the old file format".into(),
                breaking: true,
            }],
        },
        HiddenChange {
            reason: MERGE_SKIPPED,
            merge_id: "a3913b9cccccccc".into(),
            merge_subject: "chore: tidy".into(),
            commits: vec![],
        },
    ];
    let lines = review_lines(&hidden);
    assert_eq!(lines.len(), 5);
    assert!(lines[0].starts_with("review: 0 releasable commit(s) are not in this entry"));
    assert_eq!(lines[1], "  a3913b9 chore: tidy");
    assert!(lines[2].starts_with("review: 1 breaking commit(s)"));
    assert_eq!(lines[3], "  1b10a69 feat(io): new storage");
    assert_eq!(lines[4], "    56f0f26 feat(io)!: drop the old file format");
}

#[test]
fn a_run_that_did_not_finish_is_no_draft_and_names_a_process_that_may_be_left() {
    use crate::process::stand_in;
    let cancel = Cancel::new();
    let drafted = |end| {
        let _ends = stand_in::ends("git-cliff", "--offline", [Err(end)]);
        cliff("", None, &cancel).draft().expect_err("no draft")
    };
    assert_eq!(
        drafted(RunError::TimedOut),
        Fault::failed("could not run git-cliff: timed out after 300 seconds")
    );
    assert_eq!(
        drafted(RunError::CleanupUnconfirmed("a process is left".into())),
        Fault::CleanupUnconfirmed("a process is left".into())
    );
}

/// A subject may hold any control character but a line break, and none of them drops its
/// commit from the draft or cuts its subject.
#[test]
fn a_control_character_in_a_subject_keeps_its_commit() {
    let directory = tempfile::tempdir().expect("scratch");
    let root = dunce::canonicalize(directory.path()).expect("canonical");
    let git = |arguments: &[&str]| {
        let mut all = vec![
            "-c",
            "user.name=Example",
            "-c",
            "user.email=dev@example.invalid",
        ];
        all.extend(arguments);
        let output = crate::git::run(&root, &all, None, &Cancel::new()).expect("git");
        assert!(output.success(), "{}", output.message("git failed"));
        String::from_utf8(output.stdout)
            .expect("UTF-8")
            .trim()
            .to_owned()
    };
    git(&["init", "-q", "-b", "main"]);
    for subject in ["feat: one\u{1f}two", "fix: three\u{c}four"] {
        git(&["commit", "-q", "--allow-empty", "-m", subject]);
        let commit = git(&["rev-parse", "HEAD"]);
        let history = History::read(&root, "", &Cancel::new()).expect("history");
        assert_eq!(
            history.subjects.get(&commit).map(String::as_str),
            Some(subject)
        );
    }
}
