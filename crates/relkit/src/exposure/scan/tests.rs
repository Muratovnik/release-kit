//! Unit tests of the worktree scan: what one file is found to carry, the order of the
//! report, and the budget of bytes the workers share.

use super::*;
use crate::config;
use crate::owner::{OwnerPattern, PatternKind};
use std::sync::atomic::AtomicU64;

/// A worktree in a scratch directory holding `files`, listed in this order.
fn worktree(files: &[(&str, &[u8])]) -> (tempfile::TempDir, Inventory) {
    let directory = tempfile::tempdir().expect("scratch");
    let mut inventory = Inventory::default();
    for (relative, content) in files {
        let path = directory.path().join(relative);
        std::fs::create_dir_all(path.parent().expect("a parent")).expect("directories");
        std::fs::write(&path, content).expect("write");
        inventory.worktree.push(GitPath::new(relative.as_bytes()));
    }
    (directory, inventory)
}

fn policy(root: &Path, exposure: &str, rules: OwnerRules) -> Policy {
    Policy {
        config: config::parse(root, &format!("[exposure]\n{exposure}")).expect("relkit.toml"),
        owner: None,
        rules,
    }
}

fn values(names: &[&str]) -> OwnerRules {
    OwnerRules {
        private_values: names.iter().map(|name| (*name).to_owned()).collect(),
        ..OwnerRules::default()
    }
}

fn scan(scan: &ExposureScan, root: &Path, inventory: &Inventory) -> PolicyOutcome {
    scan.scan(root, inventory, &Cancel::new())
        .expect("the scan")
}

// Assembled from pieces, so this source holds no home directory for an audit to find.
const HOME: &[u8] = concat!("cwd=/ho", "me/someone/src\n").as_bytes();

#[test]
fn a_file_is_judged_by_its_path_and_its_content_with_its_kinds_sorted() {
    let (directory, inventory) = worktree(&[
        (
            "internalservice/AGENTS.md",
            concat!("OwnerTracker on /ho", "me/someone/src\n").as_bytes(),
        ),
        ("clean.md", b"# Example\n"),
    ]);
    let rules = OwnerRules {
        owner_workflows: vec!["OwnerTracker".into()],
        ..values(&["InternalService"])
    };
    let policy = policy(directory.path(), "", rules);

    let outcome = scan(&ExposureScan::new(&policy), directory.path(), &inventory);

    // The private value is in the path, the workflow and the home directory in the text.
    let path = "internalservice/AGENTS.md";
    assert_eq!(
        outcome.exposure,
        json!({
            "new": [
                {"path": path, "kind": "home-directory", "detail": "line 1, column 17"},
                {"path": path, "kind": "owner-workflow",
                 "detail": "declared by the private owner policy"},
                {"path": path, "kind": "private-value", "detail": ""},
            ],
            "baselined": [],
            "stale": [],
            "unreadable": [],
            "excluded": [],
        })
    );
    assert_eq!(
        outcome.failures,
        [
            "internalservice/AGENTS.md: home-directory (line 1, column 17)",
            "internalservice/AGENTS.md: owner-workflow (declared by the private owner policy)",
            "internalservice/AGENTS.md: private-value",
        ]
    );
    assert!(outcome.baselined.is_empty());
}

#[test]
fn owner_patterns_and_switched_on_rules_report_their_kinds() {
    let (directory, inventory) = worktree(&[
        ("docs/record.md", b"record rec_1234\n"),
        (
            "trailer.txt",
            concat!("Co-Authored-By: Clau", "de <bot@example.invalid>\n").as_bytes(),
        ),
        ("plan.md", concat!("ca", "rd: 123\n").as_bytes()),
    ]);
    let rules = OwnerRules {
        patterns: vec![OwnerPattern {
            name: "record".into(),
            kind: PatternKind::PersonalData,
            expression: r"\brec_[0-9]{4}\b".into(),
            regex: config::compile_expression(r"\brec_[0-9]{4}\b", false).expect("pattern"),
        }],
        ..OwnerRules::default()
    };
    let policy = policy(directory.path(), "forbid_ai_attribution = true\n", rules);

    let outcome = scan(&ExposureScan::new(&policy), directory.path(), &inventory);

    // Planning references are not switched on, so plan.md passes.
    assert_eq!(
        outcome.failures,
        [
            "docs/record.md: personal-data (matched a private owner rule)",
            "trailer.txt: ai-attribution (machine authorship or review attribution)",
        ]
    );
}

#[test]
fn the_report_keeps_the_inventory_order_whatever_the_sizes_and_the_budget() {
    // Sizes rise along the inventory, so the largest-first schedule judges them in the
    // reverse order; a budget of one byte lets only one file be held at a time.
    let large = [HOME, &vec![b'x'; 64 * 1024]].concat();
    let medium = [HOME, &vec![b'x'; 1024]].concat();
    let (directory, inventory) = worktree(&[
        ("a.txt", HOME),
        ("b.txt", &medium),
        ("c.txt", &large),
        ("d.txt", b"clean\n"),
        ("e.txt", HOME),
    ]);
    let policy = policy(directory.path(), "", OwnerRules::default());
    let mut rules = ExposureScan::new(&policy);
    rules.budget = 1;

    let outcome = scan(&rules, directory.path(), &inventory);

    let kind = "home-directory (line 1, column 5)";
    assert_eq!(
        outcome.failures,
        ["a.txt", "b.txt", "c.txt", "e.txt"].map(|path| format!("{path}: {kind}"))
    );
}

#[test]
fn an_unreadable_payload_fails_and_keeps_the_kinds_of_its_path() {
    let (directory, mut inventory) = worktree(&[("notes.md", HOME)]);
    // A directory under a file's name cannot be read as one.
    std::fs::create_dir(directory.path().join("store.key")).expect("directory");
    inventory.worktree.push(GitPath::new("store.key"));
    let policy = policy(directory.path(), "", OwnerRules::default());

    let outcome = scan(&ExposureScan::new(&policy), directory.path(), &inventory);

    assert_eq!(outcome.exposure["unreadable"], json!(["store.key"]));
    assert_eq!(
        outcome.failures,
        [
            "notes.md: home-directory (line 1, column 5)",
            "store.key: forbidden-kind",
            "could not read store.key",
        ]
    );
}

#[test]
fn a_requested_stop_ends_the_scan_as_interrupted() {
    let (directory, inventory) = worktree(&[("notes.md", HOME)]);
    let policy = policy(directory.path(), "", OwnerRules::default());
    let cancel = Cancel::new();
    cancel.request();

    let outcome = ExposureScan::new(&policy).scan(directory.path(), &inventory, &cancel);

    assert_eq!(outcome, Err(Fault::Interrupted));
}

#[cfg(unix)]
#[test]
fn a_symlink_is_judged_by_the_target_it_records() {
    let (directory, mut inventory) = worktree(&[("inside.md", b"clean\n")]);
    for (link, target) in [("out", "../elsewhere/file"), ("in", "inside.md")] {
        std::os::unix::fs::symlink(target, directory.path().join(link)).expect("symlink");
        inventory.worktree.push(GitPath::new(link));
    }
    let policy = policy(directory.path(), "", OwnerRules::default());

    let outcome = scan(&ExposureScan::new(&policy), directory.path(), &inventory);

    assert_eq!(outcome.failures, ["out: escapes-repository"]);
}

#[test]
fn the_budget_never_lends_more_than_it_holds_and_lends_all_of_it_to_a_larger_file() {
    let budget = Budget::new(10);
    let lent = AtomicU64::new(0);
    let most = AtomicU64::new(0);
    std::thread::scope(|scope| {
        for bytes in [6, 6, 6, 6, 50] {
            let (budget, lent, most) = (&budget, &lent, &most);
            scope.spawn(move || {
                let _held = budget.hold(bytes);
                let now = lent.fetch_add(bytes.min(10), Ordering::SeqCst) + bytes.min(10);
                most.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(20));
                lent.fetch_sub(bytes.min(10), Ordering::SeqCst);
            });
        }
    });
    let most = most.into_inner();
    assert!(most <= 10, "{most} bytes lent at once");
    assert_eq!(
        *budget.free.lock().expect("budget"),
        10,
        "every hold returned"
    );
}

#[test]
fn an_excluded_path_is_listed_and_meets_only_the_owners_checks() {
    let (directory, inventory) = worktree(&[
        ("tests/home.txt", HOME),
        ("tests/someservice.key", b"Someservice\n"),
        ("docs/home.txt", HOME),
    ]);
    let policy = policy(
        directory.path(),
        "exclude = [\"tests/*\"]\n\
         [exposure.baseline]\n\
         \"tests/home.txt\" = [\"home-directory\"]\n",
        values(&["Someservice"]),
    );

    let outcome = scan(&ExposureScan::new(&policy), directory.path(), &inventory);

    // The forbidden suffix and the machine path are public rules, which the exclusion
    // suppresses; the private value in the name and in the text is the owner's. The
    // excluded path's record is not stale.
    assert_eq!(
        outcome.exposure["excluded"],
        json!(["tests/home.txt", "tests/someservice.key"])
    );
    assert_eq!(
        outcome.failures,
        [
            "tests/someservice.key: private-value",
            "docs/home.txt: home-directory (line 1, column 5)",
        ]
    );
}

#[test]
fn the_baseline_accepts_its_findings_and_a_record_without_one_is_stale() {
    let (directory, inventory) = worktree(&[("config.toml", HOME), ("clean.toml", b"x\n")]);
    let policy = policy(
        directory.path(),
        "[exposure.baseline]\n\
         \"config.toml\" = [\"home-directory\"]\n\
         \"clean.toml\" = [\"home-directory\", \"private-value\"]\n",
        OwnerRules::default(),
    );

    let outcome = scan(&ExposureScan::new(&policy), directory.path(), &inventory);

    assert_eq!(
        outcome.baselined,
        ["config.toml: home-directory (line 1, column 5)"]
    );
    // No private value is declared, so that record cannot be judged.
    assert_eq!(
        outcome.failures,
        ["clean.toml: no longer carries 'home-directory'; remove it from the baseline"]
    );
}

#[test]
fn a_path_that_is_not_utf8_matches_no_baseline_record_by_its_lossy_name() {
    // The reported name is lossy; a record written with U+FFFD names a UTF-8 path.
    let lossy = "a\u{FFFD}.txt";
    let judged = |named: bool, excluded: bool| Judged {
        path: lossy.into(),
        named,
        found: if excluded {
            Vec::new()
        } else {
            vec![("home-directory".into(), String::new())]
        },
        unreadable: false,
        excluded,
        owner_policy_file: false,
    };
    let baseline = vec![(lossy.to_owned(), vec!["home-directory".to_owned()])];
    let stale = format!("{lossy}: no longer carries 'home-directory'; remove it from the baseline");
    let reported = |file: Judged| report(vec![file], &baseline, Vec::new(), false);

    // A UTF-8 path of that name is what the record accepts, and an excluded one keeps
    // its record from going stale.
    assert_eq!(reported(judged(true, false)).baselined.len(), 1);
    assert!(reported(judged(true, false)).failures().is_empty());
    assert!(reported(judged(true, true)).failures().is_empty());

    let unnamed = reported(judged(false, false));
    assert!(unnamed.baselined.is_empty());
    assert_eq!(
        unnamed.failures(),
        [format!("{lossy}: home-directory"), stale.clone()]
    );
    assert_eq!(reported(judged(false, true)).failures(), [stale]);
}

// macOS file systems refuse a name that is not UTF-8 (EILSEQ), so no tree there has one.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a_file_whose_name_is_not_utf8_meets_no_record_and_no_exclusion_by_its_lossy_name() {
    use std::os::unix::ffi::OsStrExt;
    let directory = tempfile::tempdir().expect("scratch");
    let mut inventory = Inventory::default();
    // The second name's two undecodable bytes are one U+FFFD in its lossy name.
    for name in [&b"a\xff.txt"[..], b"b\xe2\x82.txt", b"c\xfe.txt"] {
        let path = directory.path().join(std::ffi::OsStr::from_bytes(name));
        std::fs::write(path, HOME).expect("write");
        inventory.worktree.push(GitPath::new(name));
    }
    let policy = policy(
        directory.path(),
        "exclude = [\"b?.txt\", \"c*\"]\n\
         [exposure.baseline]\n\
         \"a\u{FFFD}.txt\" = [\"home-directory\"]\n",
        OwnerRules::default(),
    );

    let outcome = scan(&ExposureScan::new(&policy), directory.path(), &inventory);

    // A wildcard still covers an undecodable byte, as it covers any character.
    assert_eq!(outcome.exposure["excluded"], json!(["c\u{FFFD}.txt"]));
    assert!(outcome.baselined.is_empty(), "{:?}", outcome.baselined);
    assert_eq!(
        outcome.failures,
        [
            "a\u{FFFD}.txt: home-directory (line 1, column 5)",
            "b\u{FFFD}.txt: home-directory (line 1, column 5)",
            "a\u{FFFD}.txt: no longer carries 'home-directory'; remove it from the baseline",
        ]
    );
}

#[test]
fn a_submodule_is_an_external_repository_and_is_not_read() {
    let (directory, mut inventory) = worktree(&[("README.md", b"# Example\n")]);
    for (path, content) in [("vendor/library", HOME), ("tests/library", HOME)] {
        let checkout = directory.path().join(path);
        std::fs::create_dir_all(&checkout).expect("checkout");
        std::fs::write(checkout.join("README.md"), content).expect("write");
        inventory.worktree.push(GitPath::new(path));
        inventory.index.push(crate::inventory::IndexEntry {
            path: GitPath::new(path),
            fields: ["160000", "1111111111111111111111111111111111111111", "0"]
                .map(String::from)
                .to_vec(),
        });
    }
    let policy = policy(
        directory.path(),
        "exclude = [\"tests/*\"]\n",
        OwnerRules::default(),
    );

    let outcome = scan(&ExposureScan::new(&policy), directory.path(), &inventory);

    let detail = "Git submodule content is not audited";
    assert_eq!(
        outcome.failures,
        [
            format!("vendor/library: external-repository ({detail})"),
            format!("tests/library: external-repository ({detail})"),
        ]
    );
    assert_eq!(outcome.exposure["unreadable"], json!([]));
    assert_eq!(outcome.exposure["excluded"], json!(["tests/library"]));
}

fn git(root: &Path, arguments: &[&str]) {
    let output = crate::git::run(root, arguments, None, &Cancel::new()).expect("git");
    assert!(output.success(), "{}", output.message("git failed"));
}

#[test]
fn skip_worktree_paths_are_judged_by_their_indexed_bytes_piece_by_piece() {
    let directory = tempfile::tempdir().expect("scratch");
    let root = directory.path();
    git(root, &["init", "-q"]);
    std::fs::write(root.join("a.md"), HOME).expect("write");
    std::fs::write(root.join("b.md"), [HOME, b"x"].concat()).expect("write");
    std::fs::write(root.join("c.md"), b"clean\n").expect("write");
    git(root, &["add", "-A"]);
    git(
        root,
        &["update-index", "--skip-worktree", "a.md", "b.md", "c.md"],
    );
    // What the worktree holds is not what is published.
    std::fs::write(root.join("a.md"), b"clean\n").expect("write");
    std::fs::remove_file(root.join("b.md")).expect("remove");
    std::fs::write(root.join("c.md"), HOME).expect("write");
    let inventory = Inventory::take(root, &Cancel::new()).expect("inventory");
    let policy = policy(root, "", OwnerRules::default());
    let mut rules = ExposureScan::new(&policy);
    // One byte a piece: each object is read by a process of its own.
    rules.budget = 1;

    let outcome = scan(&rules, root, &inventory);

    assert_eq!(
        outcome.failures,
        [
            "a.md: home-directory (line 1, column 5)",
            "b.md: home-directory (line 1, column 5)"
        ]
    );
}
