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

/// What the reading of every blob in `inventory` reports to the content search for
/// `value`: nothing when a blob cannot be read.
fn holding(
    root: &Path,
    inventory: &BlobInventory,
    value: &str,
) -> mpsc::Receiver<BTreeSet<String>> {
    let (found, matching) = mpsc::channel();
    let objects: Vec<String> = inventory.paths.keys().cloned().collect();
    let probe = line_probe(&[value]).expect("a probe");
    if let Ok(blobs) = git::batch_objects(root, &objects, "blob", &Cancel::new()) {
        let holding = blobs
            .into_iter()
            .filter(|(_, payload)| probe.is_match(payload))
            .map(|(object, _)| object)
            .collect();
        found.send(holding).expect("the receiver");
    }
    matching
}

/// The probe stands in for Git's own search of every blob, so it may match more, never
/// less: Git searches for the same names without case in text and in binary.
#[test]
fn the_probe_matches_every_blob_git_finds_a_line_in() {
    let directory = tempfile::tempdir().expect("directory");
    let root = dunce::canonicalize(directory.path()).expect("canonical");
    let cancel = Cancel::new();
    git_in(&root, &["init", "-q", "-b", "main"]);
    let contents: [&[u8]; 9] = [
        b"a SOME.service (X) line\n",
        b"\x00\x01some.Service (x)\xff\xfe",
        b"someXservice (x)\n",
        "Проект Восток\n".as_bytes(),
        "ПРОЕКТ ВОСТОК\n".as_bytes(),
        b"d:\\\\USERS\\someone\n",
        b"see /Home/someone\n",
        b"C:/documents and settings/x\n",
        b"nothing\n",
    ];
    let objects: Vec<String> = contents
        .iter()
        .map(|content| {
            let arguments = ["hash-object", "-w", "--stdin"];
            let written = git::run(&root, &arguments, Some(content.to_vec()), &cancel);
            strip(&text(&written.expect("git").stdout)).to_owned()
        })
        .collect();
    let literals = ["Some.service (x)", "проект восток"];
    let probe = line_probe(&literals).expect("a probe");
    let mut patterns = LINE_PATTERNS.map(str::to_owned).to_vec();
    patterns.extend(literals.map(escape));
    let expression = format!("({})\n", patterns.join("|"));
    let names: Vec<&str> = objects.iter().map(String::as_str).collect();
    let arguments = ["grep", "-a", "-i", "-l", "-E", "-f", "-"];
    let found = search(
        &root,
        &names,
        &arguments,
        &[],
        GREP_BLOBS,
        &expression,
        &cancel,
    )
    .expect("git grep");
    let found = text(&found[0].stdout);
    let found: HashSet<&str> = found.lines().collect();
    // Whether Git folds the case of other letters than ASCII ones depends on its build.
    assert!(found.len() >= 5, "{found:?}");
    for (object, content) in objects.iter().zip(contents) {
        let matches = probe.is_match(content);
        assert!(
            matches || !found.contains(object.as_str()),
            "{}",
            String::from_utf8_lossy(content)
        );
    }
    assert!(!probe.is_match(contents[2]) && !probe.is_match(contents[8]));
}

/// A blob whose matching lines all pass is left out of the search of the trees; one this
/// reading cannot settle as that search would stays in it.
#[test]
fn only_a_blob_with_a_refused_or_unsettled_line_is_searched_for_in_the_trees() {
    let directory = tempfile::tempdir().expect("directory");
    let root = dunce::canonicalize(directory.path()).expect("canonical");
    let cancel = Cancel::new();
    git_in(&root, &["init", "-q", "-b", "main"]);
    let mut inventory = BlobInventory::default();
    let mut objects = Vec::new();
    for (content, paths) in [
        (&b"proof allowed\nproof fine\n"[..], &["passes.txt"][..]),
        (b"proof allowed\nproof refused\n", &["refused.txt"]),
        (b"proof here\n", &["passes.md", "strict/here.md"]),
        (b"\x00proof binary\n", &["binary.dat"]),
        (b"proof one\rtwo\n", &["carriage-return.txt"]),
        (b"proof colon\n", &["a:b.txt"]),
        (b"proof quoted\n", &["\u{444}.txt"]),
    ] {
        let arguments = ["hash-object", "-w", "--stdin"];
        let written = git::run(&root, &arguments, Some(content.to_vec()), &cancel).expect("git");
        let object = strip(&text(&written.stdout)).to_owned();
        for path in paths {
            inventory.add(b"100644", object.clone(), (*path).to_owned());
        }
        objects.push(object);
    }
    let names: Vec<&str> = objects.iter().map(String::as_str).collect();
    let breaks = |relative: &str, content: &str| {
        content.ends_with("refused") || relative.starts_with("strict/")
    };
    let left = unsettled(&root, &names, &inventory, "proof\n", breaks, &cancel).expect("read");
    assert_eq!(left, names[1..]);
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
    let candidates = |expression: &str| {
        search_paths(
            &root,
            &commits,
            &inventory,
            &holding(&root, &inventory, expression.trim_end()),
            expression,
            |_, _| true,
            &cancel,
        )
        .expect("probe")
    };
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
                Files::Holding(&inventory, &holding(&root, &inventory, "owner-proof")),
                expression,
                |_, _| true,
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
            Files::Pushed(&pushed),
            expression,
            |_, _| true,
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
                Files::Holding(&inventory, &holding(&root, &inventory, "owner-proof")),
                expression,
                |_, _| true,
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
        search_paths(
            &root,
            &rewritten,
            &inventory,
            &holding(&root, &inventory, expression.trim_end()),
            expression,
            |_, _| true,
            &cancel
        )
        .expect("check coverage")
        .is_none()
    );
    assert_eq!(
        stdout(
            search_lines(
                &root,
                &rewritten,
                Files::Holding(&inventory, &holding(&root, &inventory, "owner-proof")),
                expression,
                |_, _| true,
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
        search_paths(
            &root,
            &commits,
            &broken,
            &holding(&root, &broken, expression.trim_end()),
            expression,
            |_, _| true,
            &cancel
        )
        .expect("broken probe")
        .is_none()
    );
    assert_eq!(
        stdout(
            search_lines(
                &root,
                &commits,
                Files::Holding(&broken, &holding(&root, &broken, "owner-proof")),
                expression,
                |_, _| true,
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
        search_paths(
            &root,
            &commits_with_raw_path,
            &raw,
            &holding(&root, &raw, expression.trim_end()),
            expression,
            |_, _| true,
            &cancel
        )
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
                Files::Holding(&raw, &holding(&root, &raw, "owner-proof")),
                expression,
                |_, _| true,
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

/// A commit of the empty tree with these raw fields, and a branch at it: Git's own
/// commands would clean some of them.
fn raw_commit(root: &Path, name: &str, author: &str, committer: &str, message: &[u8]) -> String {
    let cancel = Cancel::new();
    let written = |arguments: &[&str], content: Vec<u8>| {
        let output = git::run(root, arguments, Some(content), &cancel).expect("git");
        assert!(output.success(), "{}", output.message("git failed"));
        strip(&text(&output.stdout)).to_owned()
    };
    let tree = written(&["hash-object", "-t", "tree", "-w", "--stdin"], Vec::new());
    let mut content = format!(
        "tree {tree}\nauthor {author} 1700000000 +0000\ncommitter {committer} 1700000000 +0000\n\n"
    )
    .into_bytes();
    content.extend_from_slice(message);
    let commit = written(
        &[
            "hash-object",
            "-t",
            "commit",
            "-w",
            "--stdin",
            "--literally",
        ],
        content,
    );
    git_in(
        root,
        &["update-ref", &format!("refs/heads/{name}"), &commit],
    );
    commit
}

/// The sorted verdict of the whole history under `exposure` and one private value.
fn verdict(root: &Path, exposure: &str) -> Vec<String> {
    let policy = Policy {
        config: crate::config::parse(root, exposure).expect("relkit.toml"),
        owner: None,
        rules: crate::owner::OwnerRules {
            private_values: vec!["Someservice".into()],
            ..crate::owner::OwnerRules::default()
        },
    };
    let mut failures = History::new(&policy)
        .failures(root, None, None, &Cancel::new())
        .expect("a verdict");
    failures.sort();
    failures
}

/// A message may hold the control characters a listing could separate its records with,
/// and even a NUL, where Git ends every message it prints. A ref name may hold U+2028,
/// which ends a line for some readers.
#[test]
fn no_character_of_a_message_or_a_ref_name_hides_what_follows_it() {
    let directory = tempfile::tempdir().expect("directory");
    let root = dunce::canonicalize(directory.path()).expect("canonical");
    git_in(&root, &["init", "-q", "-b", "main"]);
    git_in(&root, &["commit", "-q", "--allow-empty", "-m", "first"]);
    let owner = "Example Maintainer <maintainer@example.invalid>";
    let mut expected: Vec<String> = ["\u{1e}", "\u{1f}", "\u{1c}", "\u{c}", "\u{2028}", "\0"]
        .iter()
        .enumerate()
        .map(|(index, separator)| {
            let message = format!("docs: tidy{separator}describe Someservice\n");
            let name = format!("b{index}");
            let commit = raw_commit(&root, &name, owner, owner, message.as_bytes());
            format!("history {}: commit-message: private-value", short(&commit))
        })
        .collect();
    git_in(&root, &["branch", "tidy\u{2028}Someservice"]);
    expected.push("history ref refs/heads/tidy\u{2028}Someservice: private-value".into());
    expected.sort();
    assert_eq!(verdict(&root, "[exposure]\n"), expected);
}

/// A name in an identity may hold the same control characters.
#[test]
fn no_character_of_an_identity_hides_the_agent_beside_it() {
    let directory = tempfile::tempdir().expect("directory");
    let root = dunce::canonicalize(directory.path()).expect("canonical");
    git_in(&root, &["init", "-q", "-b", "main"]);
    git_in(&root, &["commit", "-q", "--allow-empty", "-m", "first"]);
    let owner = "Example Maintainer <maintainer@example.invalid>";
    let mut expected: Vec<String> = ["\u{1e}", "\u{1f}", "\u{2028}"]
        .iter()
        .enumerate()
        .map(|(index, separator)| {
            let agent = format!("Bot{separator}Clau\u{64}e <bot@example.invalid>");
            let commit = raw_commit(&root, &format!("b{index}"), owner, &agent, b"docs: tidy\n");
            format!(
                "history {}: commit-identity: ai-attribution",
                short(&commit)
            )
        })
        .collect();
    expected.sort();
    let exposure =
        format!("[exposure]\nforbid_ai_attribution = true\nowner_identities = [\"{owner}\"]\n");
    assert_eq!(verdict(&root, &exposure), expected);
}
