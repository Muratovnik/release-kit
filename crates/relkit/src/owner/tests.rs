//! Unit tests of owner policy loading and selection.

use super::*;

/// A private root in a scratch directory holding `values` and `semantic` when given.
fn scratch_policy(
    values: Option<&[u8]>,
    semantic: Option<&str>,
) -> (tempfile::TempDir, OwnerPolicy) {
    let directory = tempfile::tempdir().expect("scratch");
    let policy = OwnerPolicy::at(directory.path().to_path_buf());
    if let Some(values) = values {
        std::fs::write(&policy.values_path, values).expect("values");
    }
    if let Some(semantic) = semantic {
        std::fs::write(&policy.semantic_path, semantic).expect("semantic");
    }
    (directory, policy)
}

fn refusal(semantic: &str) -> String {
    let (_directory, policy) = scratch_policy(None, Some(semantic));
    match policy.load() {
        Ok(_) => panic!("accepted:\n{semantic}"),
        Err(error) => error.to_string(),
    }
}

fn one_pattern(name: &str, kind: &str, expression: &str) -> String {
    format!(
        "version = 1\n[[patterns]]\nname = '{name}'\nkind = '{kind}'\nexpression = '{expression}'\n"
    )
}

#[test]
fn private_values_are_the_stripped_lines_that_are_not_comments() {
    let (_directory, policy) = scratch_policy(
        Some(b"# a comment\n  Someservice  \r\n\n\tOther\xe2\x80\xa8Third\r# Fourth\nSome thing\n"),
        None,
    );
    let rules = policy.load().expect("valid");
    assert_eq!(
        rules.private_values,
        ["Someservice", "Other", "Third", "Some thing"]
    );
    assert!(rules.owner_workflows.is_empty() && rules.patterns.is_empty());
}

#[test]
fn the_semantic_policy_loads_workflows_and_compiled_patterns() {
    let (_directory, policy) = scratch_policy(
        None,
        Some(
            "version = 1\nowner_workflows = [' Someflow ', 'Someflow', 'Board']\n\
             [[patterns]]\nname = 'card'\nkind = 'owner-workflow'\nexpression = 'CARD-[0-9]+'\n\
             [[patterns]]\nname = 'host'\nkind = 'machine-observation'\nexpression = '(?i)desktop-\\w+'\n",
        ),
    );
    let rules = policy.load().expect("valid");
    assert!(rules.private_values.is_empty());
    assert_eq!(rules.owner_workflows, ["Someflow", "Board"]);
    let names: Vec<(&str, &str)> = rules
        .patterns
        .iter()
        .map(|pattern| (pattern.name.as_str(), pattern.kind.as_str()))
        .collect();
    assert_eq!(
        names,
        [("card", "owner-workflow"), ("host", "machine-observation")]
    );
    assert!(rules.patterns[0].regex.is_match("see CARD-12"));
    assert!(rules.patterns[1].regex.is_match("DESKTOP-ABC"));
    assert_eq!(rules.patterns[1].expression, "(?i)desktop-\\w+");
}

/// An owner pattern's classes are the `regex` crate's, not Python's: each assertion is
/// one of the differences `crates/conformance/DIFFERENCES.md` lists for them.
#[test]
fn owner_pattern_classes_are_the_regex_crates() {
    let (_directory, policy) = scratch_policy(
        None,
        Some(
            "version = 1\n\
             [[patterns]]\nname = 'word'\nkind = 'personal-data'\nexpression = '\\w'\n\
             [[patterns]]\nname = 'space'\nkind = 'personal-data'\nexpression = '\\s'\n\
             [[patterns]]\nname = 'letter'\nkind = 'personal-data'\nexpression = '(?i)[a-z]'\n",
        ),
    );
    let rules = policy.load().expect("valid");
    let [word, space, letter] = &rules.patterns[..] else {
        panic!("three patterns");
    };
    // Python's \w takes the other numbers and leaves the combining marks out.
    assert!(!word.regex.is_match("\u{b2}") && !word.regex.is_match("\u{bd}"));
    assert!(word.regex.is_match("\u{301}") && word.regex.is_match("a"));
    // Python's \s takes U+001C to U+001F.
    assert!(!space.regex.is_match("\u{1c}") && !space.regex.is_match("\u{1f}"));
    assert!(space.regex.is_match(" "));
    // Python's (?i)[a-z] takes the dotted capital and the dotless small i.
    assert!(!letter.regex.is_match("\u{130}") && !letter.regex.is_match("\u{131}"));
    assert!(letter.regex.is_match("K"));
}

#[test]
fn an_owner_pattern_the_syntax_lacks_is_refused_by_name_without_its_expression() {
    let cases = [
        ("(?<=Some)service", Some("look-around")),
        ("Some(?!thing)", Some("look-around")),
        ("(Some)\\1", Some("backreferences are not supported")),
        ("(?>Some)service", None),
        ("(?(1)Some|service)", None),
        ("(?a)Some\\w+", Some("unrecognized flag")),
        ("[", None),
    ];
    for (expression, construct) in cases {
        let message = refusal(&one_pattern("secret-name", "personal-data", expression));
        assert!(
            message.starts_with("owner pattern secret-name is invalid: "),
            "{expression}: {message}"
        );
        assert!(!message.contains(expression), "{expression}: {message}");
        assert!(!message.contains("Some"), "{expression}: {message}");
        if let Some(construct) = construct {
            assert!(message.contains(construct), "{expression}: {message}");
        }
    }
}

#[test]
fn an_invalid_semantic_policy_is_refused_as_the_reference_refuses_it() {
    let cases = [
        (
            "colour = 1\n",
            "unknown owner semantic policy key(s): colour",
        ),
        ("version = 2\n", "owner semantic policy version must be 1"),
        ("version = '1'\n", "owner semantic policy version must be 1"),
        (
            "owner_workflows = 'Board'\n",
            "owner_workflows must be a list of non-empty strings",
        ),
        (
            "owner_workflows = [' ']\n",
            "owner_workflows must be a list of non-empty strings",
        ),
        (
            "owner_workflows = [\"a\\nb\"]\n",
            "owner_workflows must be a list of non-empty strings",
        ),
        ("patterns = 'x'\n", "patterns must be an array of tables"),
        (
            "[[patterns]]\nname = 'a'\nkind = 'personal-data'\n",
            "each owner pattern must contain name, kind, and expression",
        ),
        (
            "[[patterns]]\nname = 'a'\nkind = 'personal-data'\nexpression = 'x'\nflags = 'i'\n",
            "each owner pattern must contain name, kind, and expression",
        ),
        (
            "[[patterns]]\nname = 'a'\nkind = 'personal-data'\nexpression = ' '\n",
            "owner pattern fields must be non-empty strings",
        ),
        (
            "[[patterns]]\nname = 'a'\nkind = 'personal-data'\nexpression = 1\n",
            "owner pattern fields must be non-empty strings",
        ),
        (
            "[[patterns]]\nname = \"a\\nb\"\nkind = 'personal-data'\nexpression = 'x'\n",
            "owner pattern name and kind must be single-line",
        ),
        (
            "[[patterns]]\nname = 'a'\nkind = 'secret'\nexpression = 'x'\n",
            "owner pattern a kind must be one of: machine-observation, owner-workflow, \
             personal-data",
        ),
        (
            "[[patterns]]\nname = 'a'\nkind = 'personal-data'\nexpression = 'x'\n\
             [[patterns]]\nname = 'a'\nkind = 'personal-data'\nexpression = 'y'\n",
            "duplicate owner pattern name: a",
        ),
        (
            "version = 1\n",
            "owner policy is empty; add private values or a semantic owner policy",
        ),
    ];
    for (semantic, expected) in cases {
        assert_eq!(refusal(semantic), expected, "{semantic}");
    }
    // The reference compares the version with `!= 1`, which these also pass.
    for version in ["1.0", "true"] {
        let (_directory, policy) = scratch_policy(
            Some(b"Someservice\n"),
            Some(&format!("version = {version}\n")),
        );
        policy
            .load()
            .unwrap_or_else(|error| panic!("{version}: {error}"));
    }
}

#[test]
fn an_unreadable_policy_file_is_refused_without_quoting_its_contents() {
    let message = refusal("owner_workflows = [\"Someservice\n");
    assert!(
        message.starts_with("owner semantic policy could not be read: "),
        "{message}"
    );
    assert!(message.contains("(at line 1, column "), "{message}");
    assert!(!message.contains("Someservice"), "{message}");

    let (_directory, policy) = scratch_policy(Some(b"Someservice\n\xff\n"), None);
    let message = policy.load().expect_err("not UTF-8").to_string();
    assert!(
        message.starts_with("owner private-value policy is unavailable: "),
        "{message}"
    );
    assert!(message.contains(PRIVATE_VALUES_FILE), "{message}");
    assert!(!message.contains("Someservice"), "{message}");
}

/// A symbolic link at `link` to `target`, which may not exist.
fn symlink(target: &Path, link: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).expect("link");
    #[cfg(windows)]
    if target.is_dir() {
        std::os::windows::fs::symlink_dir(target, link).expect("link");
    } else {
        std::os::windows::fs::symlink_file(target, link).expect("link");
    }
}

#[test]
fn a_policy_file_that_is_not_a_regular_file_is_refused_not_read_as_empty() {
    let semantic = "version = 1\nowner_workflows = [\"Someflow\"]\n";
    for values_broken in [true, false] {
        for shape in ["directory", "broken link", "link to a directory"] {
            let (directory, policy) = if values_broken {
                scratch_policy(None, Some(semantic))
            } else {
                scratch_policy(Some(b"Someservice\n"), None)
            };
            // The usable file alone is a policy that loads.
            assert!(policy.load().is_ok(), "{shape}");
            let (broken, refusal) = if values_broken {
                (
                    &policy.values_path,
                    "owner private-value policy is unavailable: ",
                )
            } else {
                (
                    &policy.semantic_path,
                    "owner semantic policy could not be read: ",
                )
            };
            let target = directory.path().join("target");
            match shape {
                "directory" => std::fs::create_dir(broken).expect("directory"),
                "broken link" => symlink(&target, broken),
                _ => {
                    std::fs::create_dir(&target).expect("target");
                    symlink(&target, broken);
                }
            }
            let message = policy.load().expect_err(shape).to_string();
            assert!(message.starts_with(refusal), "{shape}: {message}");
            assert!(
                message.ends_with(" (not a regular file)"),
                "{shape}: {message}"
            );
            let name = broken.file_name().expect("name").to_string_lossy();
            assert!(message.contains(&*name), "{shape}: {message}");
        }
    }
}

#[test]
fn missing_files_contribute_nothing_and_a_policy_with_nothing_is_refused() {
    let (_directory, policy) = scratch_policy(None, None);
    assert_eq!(
        policy.load().expect_err("empty").to_string(),
        "owner policy is empty; add private values or a semantic owner policy"
    );
    let (_directory, policy) = scratch_policy(Some(b"# only a comment\n\n"), None);
    assert!(policy.load().is_err());
}

#[test]
fn the_override_resolves_from_the_checkout_parent_and_wins() {
    let scratch = tempfile::tempdir().expect("scratch");
    let base = dunce::canonicalize(scratch.path()).expect("canonical");
    let checkout = base.join("repository");
    std::fs::create_dir_all(checkout.join(".git")).expect("checkout");
    std::fs::create_dir_all(base.join("private")).expect("private");
    std::fs::create_dir_all(base.join("repository-private")).expect("sibling");

    let selected = select_with(&checkout, false, Some(" private ".into()))
        .expect("valid")
        .expect("selected");
    assert_eq!(selected.root, base.join("private"));
    assert_eq!(
        selected.values_path,
        base.join("private").join(PRIVATE_VALUES_FILE)
    );
    assert_eq!(
        selected.semantic_path,
        base.join("private").join(SEMANTIC_POLICY_FILE)
    );

    let absolute = select_with(&checkout, false, Some(base.join("private").into()))
        .expect("valid")
        .expect("selected");
    assert_eq!(absolute.root, base.join("private"));

    let missing = select_with(&checkout, false, Some("moved-away".into())).expect_err("missing");
    assert_eq!(
        missing.to_string(),
        format!(
            "private owner root selected by RELKIT_PRIVATE_ROOT is unavailable: {}",
            base.join("moved-away").display()
        )
    );
}

#[test]
fn the_sibling_is_used_only_when_the_policy_is_required() {
    let scratch = tempfile::tempdir().expect("scratch");
    let base = dunce::canonicalize(scratch.path()).expect("canonical");
    let checkout = base.join("repository");
    std::fs::create_dir_all(&checkout).expect("checkout");
    // Without .git the local setting is not read, and an empty override is none.
    assert_eq!(select_with(&checkout, false, None).expect("valid"), None);
    assert_eq!(
        select_with(&checkout, false, Some("  ".into())).expect("valid"),
        None
    );
    let missing = select_with(&checkout, true, None).expect_err("no sibling");
    assert!(
        missing
            .to_string()
            .starts_with("private owner root selected by the sibling convention is unavailable: "),
        "{missing}"
    );
    std::fs::create_dir_all(base.join("repository-private")).expect("sibling");
    let sibling = select_with(&checkout, true, None)
        .expect("valid")
        .expect("selected");
    assert_eq!(sibling.root, base.join("repository-private"));
}

#[test]
fn the_local_setting_must_hold_exactly_one_single_line_value() {
    assert_eq!(
        configured_value("../private\0"),
        Ok("../private".to_owned())
    );
    assert_eq!(
        configured_value(" ../private \0"),
        Ok("../private".to_owned())
    );
    let several = Err(several_values());
    assert_eq!(configured_value("a\0b\0"), several);
    assert_eq!(configured_value(" \0"), several);
    assert_eq!(
        configured_value("a\nb\0"),
        Err(OwnerPolicyError::new(
            "repository-local releasekit.privateRoot must be a single-line path"
        ))
    );
    assert_eq!(
        configured_value("a"),
        Err(OwnerPolicyError::new(
            "repository-local owner policy configuration returned malformed data"
        ))
    );
}

#[test]
fn resolving_collapses_dots_beyond_the_existing_part() {
    let scratch = tempfile::tempdir().expect("scratch");
    let base = dunce::canonicalize(scratch.path()).expect("canonical");
    std::fs::create_dir_all(base.join("a")).expect("a");
    assert_eq!(
        resolve(&base.join("a").join("..").join("b").join(".").join("c")),
        base.join("b").join("c")
    );
    assert_eq!(resolve(&base.join("a")), base.join("a"));
}

/// Python's `resolve` follows a link before the `..` after it, so `..` climbs out of
/// the link's target, not out of the directory holding the link.
#[cfg(unix)]
#[test]
fn resolving_follows_a_link_before_the_parent_after_it() {
    let scratch = tempfile::tempdir().expect("scratch");
    let base = dunce::canonicalize(scratch.path()).expect("canonical");
    std::fs::create_dir_all(base.join("real").join("inner")).expect("target");
    std::os::unix::fs::symlink(base.join("real").join("inner"), base.join("link")).expect("link");
    assert_eq!(
        resolve(&base.join("link").join("..").join("private")),
        base.join("real").join("private")
    );
}

#[test]
fn a_provider_that_is_also_an_owner_workflow_is_refused() {
    let config = config::parse(
        Path::new("repository"),
        "[exposure.providers.\"Straße\"]\nrole = \"product-data-provider\"\nallowed_surfaces = [\"docs/*\"]\n\
         [exposure.providers.Other]\nrole = \"product-data-provider\"\nallowed_surfaces = [\"docs/*\"]\n",
    )
    .expect("valid");
    let rules = OwnerRules {
        owner_workflows: vec!["STRASSE".into(), "Board".into()],
        ..OwnerRules::default()
    };
    let error = provider_overlap(&config, &rules).expect_err("overlap");
    assert_eq!(
        error.to_string(),
        format!(
            "product provider is also declared as owner workflow: Straße; remove it from \
             [exposure.providers] in {} or from the owner policy's workflows",
            Path::new("repository").join(CONFIG_NAME).display()
        )
    );
    let unrelated = OwnerRules {
        owner_workflows: vec!["Board".into()],
        ..OwnerRules::default()
    };
    assert_eq!(provider_overlap(&config, &unrelated), Ok(()));
}
