use super::*;

#[test]
fn a_value_is_searched_for_as_a_literal() {
    // What Python's `re.escape` returns for the same text.
    assert_eq!(escape("Some.service (x)"), r"Some\.service\ \(x\)");
    assert_eq!(escape("a-b|c*d"), r"a\-b\|c\*d");
    assert_eq!(escape("plain_text1"), "plain_text1");
    assert_eq!(escape("ä#&~"), r"ä\#\&\~");
}

#[test]
fn git_text_is_read_with_every_line_ending_a_newline() {
    assert_eq!(text(b"a\r\nb\rc\n\xff"), "a\nb\nc\n\u{fffd}");
    assert_eq!(short("0123456789abcdef"), "0123456789ab");
    assert_eq!(short("abc"), "abc");
}

fn git_in(root: &Path, arguments: &[&str]) -> String {
    let mut all = vec![
        "-c",
        "user.name=Example",
        "-c",
        "user.email=dev@example.invalid",
    ];
    all.extend(arguments);
    let output = git::run(root, &all, None, &Cancel::new()).expect("git");
    assert!(output.success(), "{}", output.message("git failed"));
    strip(&text(&output.stdout)).to_owned()
}

#[test]
fn tags_are_read_in_one_batch_and_an_unreadable_one_gets_gits_words() {
    let directory = tempfile::tempdir().expect("directory");
    let root = dunce::canonicalize(directory.path()).expect("canonical");
    git_in(&root, &["init", "-q", "-b", "main"]);
    git_in(&root, &["commit", "-q", "--allow-empty", "-m", "first"]);
    git_in(&root, &["tag", "-a", "inner", "-m", "inner tag"]);
    git_in(&root, &["tag", "-a", "outer", "inner", "-m", "outer tag"]);
    let inner = git_in(&root, &["rev-parse", "inner"]);
    let outer = git_in(&root, &["rev-parse", "outer"]);
    let commit = git_in(&root, &["rev-parse", "HEAD"]);
    let missing = "2".repeat(40);
    let objects = [
        outer.clone(),
        missing.clone(),
        commit.clone(),
        inner.clone(),
    ];
    let read = read_tags(&root, &objects, &Cancel::new()).expect("read");
    assert_eq!(read.len(), 4);
    let outer_text = decode_text(read[0].as_ref().expect("outer"));
    assert!(
        outer_text.contains(&format!("object {inner}\ntype tag\n")),
        "{outer_text}"
    );
    assert!(outer_text.ends_with("outer tag\n"), "{outer_text}");
    // Neither a missing object nor a commit is read as a tag; each is named as Git names
    // it, and the objects after them are still read in order.
    for (index, object) in [(1, &missing), (2, &commit)] {
        let message = read[index].as_ref().expect_err("not a tag");
        assert!(
            message.contains(object.as_str()) || message.contains(short(object)),
            "{message}"
        );
    }
    assert!(decode_text(read[3].as_ref().expect("inner")).ends_with("inner tag\n"));
    // Each target's type comes from one more process.
    let types = object_types(&root, &[inner, commit, missing], "failed", &Cancel::new());
    assert_eq!(
        types,
        Ok(vec![
            "tag".to_owned(),
            "commit".to_owned(),
            "missing".to_owned()
        ])
    );
}

#[test]
fn the_history_grep_probes_unique_blobs_and_preserves_every_matching_tree_location() {
    let directory = tempfile::tempdir().expect("directory");
    let root = dunce::canonicalize(directory.path()).expect("canonical");
    let cancel = Cancel::new();
    git_in(&root, &["init", "-q", "-b", "main"]);
    for (name, value) in [
        (".gitattributes", "hidden.txt -diff\n"),
        ("hidden.txt", "owner-proof\n"),
        ("old[1].txt", "owner-proof\n"),
        ("other.txt", "second-proof\n"),
        ("clean.txt", "nothing\n"),
    ] {
        std::fs::write(root.join(name), value).expect("fixture file");
    }
    git_in(&root, &["add", "."]);
    git_in(&root, &["commit", "-qm", "root"]);
    git_in(&root, &["branch", "side"]);
    let side = git_in(&root, &["rev-parse", "side"]);
    git_in(&root, &["mv", "old[1].txt", "new[1].txt"]);
    git_in(&root, &["commit", "-qm", "move"]);
    // Pass the same matching blob through more than one batch of commit trees.
    let tree = git_in(&root, &["write-tree"]);
    let mut parent = git_in(&root, &["rev-parse", "HEAD"]);
    for index in 0..GREP_COMMITS {
        parent = git_in(
            &root,
            &[
                "commit-tree",
                &tree,
                "-p",
                &parent,
                "-m",
                &format!("empty {index}"),
            ],
        );
    }

    std::fs::write(root.join("merge [result].txt"), "OWNER-PROOF\n").expect("merge result");
    git_in(&root, &["add", "merge [result].txt"]);
    let tree = git_in(&root, &["write-tree"]);
    let merged = git_in(
        &root,
        &[
            "commit-tree",
            &tree,
            "-p",
            &parent,
            "-p",
            &side,
            "-m",
            "merge",
        ],
    );
    git_in(&root, &["update-ref", "HEAD", &merged]);

    let inventory = blob_inventory(&root, &["HEAD".into()], None, &cancel).expect("inventory");
    let revisions = git_in(&root, &["rev-list", "HEAD"]);
    let commits: Vec<&str> = revisions.lines().collect();
    let candidates =
        |expression| search_paths(&root, &commits, &inventory, expression, &cancel).expect("probe");
    assert_eq!(
        candidates("owner-proof\n"),
        Some(vec![
            "hidden.txt",
            "merge [result].txt",
            "new[1].txt",
            "old[1].txt"
        ])
    );
    assert_eq!(candidates("second-proof\n"), Some(vec!["other.txt"]));
    assert_eq!(candidates("absent\n"), Some(Vec::new()));

    let original = |commits, expression| {
        search(
            &root,
            commits,
            &["grep", "-I", "-i", "-n", "-E", "-f", "-"],
            &[],
            GREP_COMMITS,
            expression,
            &cancel,
        )
        .expect("full Git grep")
    };
    let stdout = |results: Vec<git::Output>| {
        results
            .into_iter()
            .flat_map(|output| output.stdout)
            .collect::<Vec<_>>()
    };
    let expression = "owner-proof\n";
    let expected = stdout(original(&commits, expression));
    let found = String::from_utf8_lossy(&expected);
    assert_eq!(found.lines().count(), commits.len() + 1);
    assert!(found.contains(":old[1].txt:1:owner-proof"));
    assert!(found.contains(":new[1].txt:1:owner-proof"));
    assert!(found.contains(&format!("{merged}:merge [result].txt:1:OWNER-PROOF")));
    assert!(!found.contains("hidden.txt"));
    assert_eq!(
        stdout(
            search_lines(
                &root,
                &commits,
                &inventory,
                None,
                expression,
                |_| true,
                &cancel
            )
            .expect("narrowed")
        ),
        expected,
    );

    // A push is searched in the files it adds or changes alone, one absent from some of
    // its commits included, and the paths are literal.
    let pushed = BTreeSet::from(["merge [result].txt", "new[1].txt", "hidden.txt"]);
    let narrowed = stdout(
        search_lines(
            &root,
            &commits,
            &inventory,
            Some(&pushed),
            expression,
            |_| true,
            &cancel,
        )
        .expect("pushed files"),
    );
    let within: String = found
        .split_inclusive('\n')
        .filter(|line| pushed.contains(line.split(':').nth(1).expect("a path")))
        .collect();
    assert!(within.lines().count() < found.lines().count());
    assert_eq!(String::from_utf8_lossy(&narrowed), within);

    // A filename that cannot be disclosed uses the original search.
    assert_eq!(
        stdout(
            search_lines(
                &root,
                &commits,
                &inventory,
                None,
                expression,
                |_| false,
                &cancel
            )
            .expect("private filename fallback")
        ),
        expected
    );

    // A changed ref cannot reuse the previous inventory, even with the same revision count.
    let replacement = git_in(
        &root,
        &[
            "commit-tree",
            &tree,
            "-p",
            &parent,
            "-p",
            &side,
            "-m",
            "replacement",
        ],
    );
    let mut rewritten = commits.clone();
    rewritten[0] = &replacement;
    assert!(
        search_paths(&root, &rewritten, &inventory, expression, &cancel)
            .expect("check coverage")
            .is_none()
    );
    assert_eq!(
        stdout(
            search_lines(
                &root,
                &rewritten,
                &inventory,
                None,
                expression,
                |_| true,
                &cancel
            )
            .expect("rewritten")
        ),
        stdout(original(&rewritten, expression))
    );

    // A probe error gives the original search control of the verdict.
    let mut broken = inventory;
    broken
        .paths
        .insert("2".repeat(40), ["fake.txt".into()].into());
    assert!(
        search_paths(&root, &commits, &broken, expression, &cancel)
            .expect("broken probe")
            .is_none()
    );
    assert_eq!(
        stdout(
            search_lines(
                &root,
                &commits,
                &broken,
                None,
                expression,
                |_| true,
                &cancel
            )
            .expect("fallback")
        ),
        expected,
    );

    // Git trees can name files in other encodings even on a UTF-8 worktree.
    let matching = git_in(&root, &["rev-parse", "HEAD:new[1].txt"]);
    let mut entry = format!("100644 blob {matching}\t").into_bytes();
    entry.extend_from_slice(b"alternate-\xff.txt\0");
    let created = git::run(&root, &["mktree", "-z"], Some(entry), &cancel).expect("mktree");
    assert!(created.success(), "{}", created.message("create raw tree"));
    let tree = strip(std::str::from_utf8(&created.stdout).expect("tree ID"));
    let head = git_in(
        &root,
        &["commit-tree", tree, "-p", &merged, "-m", "raw path"],
    );
    git_in(&root, &["update-ref", "HEAD", &head]);
    let raw = blob_inventory(&root, &["HEAD".into()], None, &cancel).expect("raw inventory");
    let commits_with_raw_path: Vec<&str> = std::iter::once(head.as_str())
        .chain(commits.iter().copied())
        .collect();
    assert!(
        search_paths(&root, &commits_with_raw_path, &raw, expression, &cancel)
            .expect("raw path probe")
            .is_none()
    );
    let full = stdout(original(&commits_with_raw_path, expression));
    assert!(
        full.windows(b"alternate-".len())
            .any(|part| part == b"alternate-"),
        "the fallback fixture must yield a line finding"
    );
    assert_eq!(
        stdout(
            search_lines(
                &root,
                &commits_with_raw_path,
                &raw,
                None,
                expression,
                |_| true,
                &cancel
            )
            .expect("raw fallback")
        ),
        full
    );
}

#[test]
fn a_history_git_cannot_walk_is_refused_in_gits_words() {
    let directory = tempfile::tempdir().expect("directory");
    let root = dunce::canonicalize(directory.path()).expect("canonical");
    git_in(&root, &["init", "-q", "-b", "main"]);
    git_in(&root, &["commit", "-q", "--allow-empty", "-m", "first"]);
    let policy = Policy {
        config: crate::config::parse(&root, "[exposure]\n").expect("relkit.toml"),
        owner: None,
        rules: crate::owner::OwnerRules::default(),
    };
    let failures = || {
        History::new(&policy)
            .failures(&root, None, None, &Cancel::new())
            .expect("a verdict")
    };
    assert_eq!(failures(), Vec::<String>::new());
    // A branch at an object the repository does not have, as after a lost pack.
    let branch = root.join(".git").join("refs").join("heads").join("broken");
    std::fs::write(branch, format!("{}\n", "1".repeat(40))).expect("branch");
    let refused = failures();
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(refused[0].starts_with("fatal: "), "{refused:?}");
}
