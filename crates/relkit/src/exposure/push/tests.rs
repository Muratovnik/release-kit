//! Unit tests of the push audit's readers: the hook's input, which remote names may
//! become a ref glob, and the range a push publishes, which is what the secret scanner
//! is given. The conformance cases `push-*` hold the verdicts.

use super::*;

/// A repository with two commits on `main`, the first of them on `origin` as its
/// remote-tracking ref records, and `origin` at a hosted URL.
struct Repository {
    _directory: tempfile::TempDir,
    root: std::path::PathBuf,
    first: String,
    second: String,
}

fn git(root: &Path, arguments: &[&str]) -> String {
    let mut all = vec![
        "-c",
        "user.name=Example",
        "-c",
        "user.email=dev@example.invalid",
    ];
    all.extend(arguments);
    let output = git::run(root, &all, None, &Cancel::new()).expect("git");
    assert!(output.success(), "{}", output.message("git failed"));
    String::from_utf8(output.stdout)
        .expect("UTF-8")
        .trim()
        .to_owned()
}

fn repository() -> Repository {
    let directory = tempfile::tempdir().expect("directory");
    let root = dunce::canonicalize(directory.path()).expect("canonical");
    git(&root, &["init", "-q", "-b", "main"]);
    std::fs::write(root.join("a.txt"), "one\n").expect("write");
    git(&root, &["add", "a.txt"]);
    git(&root, &["commit", "-q", "-m", "first"]);
    let first = git(&root, &["rev-parse", "HEAD"]);
    git(
        &root,
        &[
            "remote",
            "add",
            "origin",
            "https://example.invalid/project.git",
        ],
    );
    git(&root, &["update-ref", "refs/remotes/origin/main", &first]);
    std::fs::write(root.join("b.txt"), "two\n").expect("write");
    git(&root, &["add", "b.txt"]);
    git(&root, &["commit", "-q", "-m", "second"]);
    let second = git(&root, &["rev-parse", "HEAD"]);
    Repository {
        _directory: directory,
        root,
        first,
        second,
    }
}

fn update(local: &str, remote_ref: &str, remote: &str) -> PushedRef {
    PushedRef {
        local_ref: "refs/heads/main".into(),
        local_sha: local.into(),
        remote_ref: remote_ref.into(),
        remote_sha: remote.into(),
    }
}

#[test]
fn the_scanner_is_given_the_pushed_range_and_no_other_ref() {
    let repository = repository();
    let (root, first, second) = (&repository.root, &repository.first, &repository.second);
    let cancel = Cancel::new();
    // An update subtracts the remote tip it names.
    let scope = push_scope(
        root,
        "origin",
        &[update(second, "refs/heads/main", first)],
        &cancel,
    )
    .expect("scope");
    assert_eq!(scope.log_opts(), format!("{second} --not {first}"));
    assert_eq!(scope.commits, std::slice::from_ref(second));
    assert_eq!(
        scope.references,
        [(
            "refs/heads/main".to_owned(),
            "commit".to_owned(),
            second.clone()
        )]
    );
    // A pushed commit is read by its range, so it is no tip to read apart.
    assert_eq!(scope.tips, Vec::<String>::new());
    // A new ref subtracts what the remote's tracking refs hold; a URL subtracts nothing.
    let created = [update(second, "refs/heads/topic", ZERO)];
    let scope = push_scope(root, "origin", &created, &cancel).expect("scope");
    assert_eq!(scope.log_opts(), format!("{second} --not --remotes=origin"));
    assert_eq!(scope.commits, std::slice::from_ref(second));
    let url = "https://example.invalid/project.git";
    let scope = push_scope(root, url, &created, &cancel).expect("scope");
    assert_eq!(scope.log_opts(), *second);
    assert_eq!(scope.commits, [second.clone(), first.clone()]);
    // A tree carries no commit, and its object is still a tip to read.
    let tree = git(root, &["rev-parse", "HEAD^{tree}"]);
    let scope = push_scope(
        root,
        "origin",
        &[update(&tree, "refs/heads/t", ZERO)],
        &cancel,
    )
    .expect("scope");
    assert_eq!(scope.log_opts(), "--all --not --all");
    assert_eq!((scope.commits.len(), &scope.tips), (0, &vec![tree.clone()]));
    assert_eq!(scope.references[0].1, "tree");
    // An object this checkout lacks refuses the audit.
    let missing = "2".repeat(40);
    assert_eq!(
        push_scope(
            root,
            "origin",
            &[update(&missing, "refs/heads/main", first)],
            &cancel
        ),
        Err(Fault::failed(
            "a pushed object is not available in this repository"
        ))
    );
}

/// An owner policy that declares `values`.
fn owned(root: &Path, values: &[&str]) -> owner::Policy {
    owner::Policy {
        config: crate::config::parse(root, "[exposure]\n").expect("relkit.toml"),
        owner: Some(owner::OwnerPolicy {
            root: root.join("private"),
            values_path: root.join("private/values"),
            semantic_path: root.join("private/semantic"),
        }),
        rules: owner::OwnerRules {
            private_values: values.iter().map(|value| (*value).to_owned()).collect(),
            ..owner::OwnerRules::default()
        },
    }
}

type Judged = (Vec<String>, Vec<(String, String, u64)>);

/// The rules over `scope` as the push audit applies them: their findings and what counts
/// as published.
fn judged(
    root: &Path,
    policy: &owner::Policy,
    scope: &PushScope,
    cancel: &Cancel,
) -> Result<Judged, Fault> {
    let published = Published::look_up(root, policy, "origin", cancel)?;
    let listed = published.listed.as_ref();
    let failures = History::new(policy).failures(root, Some(scope), listed, cancel)?;
    Ok((failures, listed.expect("a hosted remote").entries()))
}

/// Every Git process a push audit starts is repeated on every push: a clean one starts a
/// fixed number, and what the remote holds is listed only for a finding it may excuse.
#[test]
fn a_clean_push_starts_few_processes_and_a_finding_looks_up_what_the_remote_holds() {
    let repository = repository();
    let (root, first, second) = (&repository.root, &repository.first, &repository.second);
    let cancel = Cancel::new();
    let runs = || crate::process::RUNS.get();
    let before = runs();
    let scope = push_scope(
        root,
        "origin",
        &[update(second, "refs/heads/main", first)],
        &cancel,
    )
    .expect("scope");
    // The objects' types, and the pushed commits.
    assert_eq!(runs() - before, 2);
    let before = runs();
    let clean = judged(root, &owned(root, &["Someservice"]), &scope, &cancel).expect("a verdict");
    assert_eq!(clean, (Vec::new(), Vec::new()));
    // The remote's address, refs and commits; the shallow state with the grafts, and the
    // replace refs; the pushed blobs, messages and commit headers. The content search and
    // the blob reader run on threads of their own.
    assert_eq!(runs() - before, 8);

    // The pushed commit brings back a file the remote already has, and a new one.
    std::fs::write(root.join("again.txt"), "one\n").expect("write");
    std::fs::write(root.join("new.txt"), "one more\n").expect("write");
    git(root, &["add", "."]);
    git(root, &["commit", "-q", "-m", "third"]);
    let third = git(root, &["rev-parse", "HEAD"]);
    let pushed = [update(&third, "refs/heads/main", first)];
    let scope = push_scope(root, "origin", &pushed, &cancel).expect("scope");
    let (failures, listed) =
        judged(root, &owned(root, &["one"]), &scope, &cancel).expect("a verdict");
    assert!(!failures.is_empty());
    assert!(
        failures.iter().all(|failure| failure.contains("new.txt")),
        "{failures:?}"
    );
    assert!(
        listed.iter().any(|(subject, _, _)| subject == "again.txt"),
        "{listed:?}"
    );
}

/// What the remote holds cannot be walked: the finding it might excuse has no verdict.
#[test]
fn an_unreadable_published_history_is_a_fault_once_a_finding_needs_it() {
    let repository = repository();
    let root = &repository.root;
    let policy = owned(root, &[]);
    let cancel = Cancel::new();
    let published = Published::look_up(root, &policy, "origin", &cancel).expect("looked up");
    let listed = published.listed.as_ref().expect("a hosted remote");
    git(root, &["config", "core.repositoryFormatVersion", "9"]);
    assert_eq!(listed.fault(), None);
    assert!(!listed.blob(crate::rules::HOME_DIRECTORY, "0", "a.txt"));
    assert_eq!(listed.fault(), None);
    assert!(!listed.blob(crate::rules::DECLARED_NAME, "0", "a.txt"));
    assert!(matches!(listed.fault(), Some(Fault::Failed(_))));
}

const A: &str = "1111111111111111111111111111111111111111";
const ZERO: &str = "0000000000000000000000000000000000000000";

#[test]
fn the_update_lines_are_read_and_a_malformed_one_is_named_by_its_number() {
    let text = format!("refs/heads/main {A} refs/heads/main {ZERO}\n\n(delete) {ZERO} x {A}\r\n");
    let updates = parse_updates(&text).expect("updates");
    assert_eq!(updates.len(), 2);
    assert!(updates[0].creates() && !updates[0].deletes());
    assert!(updates[1].deletes() && !updates[1].creates());
    for bad in [
        format!("refs/heads/main {A} refs/heads/main\n"),
        format!("refs/heads/main {} refs/heads/main {A}\n", "AB".repeat(20)),
        format!("refs/heads/main  {A} refs/heads/main {A}\n"),
        format!("refs/heads/main {A}0 refs/heads/main {A}\n"),
    ] {
        let text = format!("\n{bad}");
        assert_eq!(
            parse_updates(&text),
            Err(
                "pre-push input line 2 is not '<local ref> <local sha> <remote ref> <remote sha>'"
                    .into()
            ),
            "{bad:?}"
        );
    }
    let sha256 = "a".repeat(64);
    assert_eq!(
        parse_updates(&format!("r {sha256} r {sha256}")).map(|updates| updates.len()),
        Ok(1)
    );
    assert_eq!(parse_updates(""), Ok(Vec::new()));
}

#[test]
fn only_a_plain_remote_name_can_become_a_ref_glob() {
    for name in ["origin", "up.stream", "a/b", "me@host", "x+y-z_1"] {
        assert!(is_remote_name(name), "{name}");
    }
    for name in [
        "",
        "https://example.invalid/project.git",
        "git@example.invalid:project.git",
        "a//b",
        "/a",
        "a/",
        "a b",
        "*",
    ] {
        assert!(!is_remote_name(name), "{name}");
    }
}
