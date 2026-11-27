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
