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
            concat!("OwnerWorkbench on /ho", "me/someone/src\n").as_bytes(),
        ),
        ("clean.md", b"# Example\n"),
    ]);
    let rules = OwnerRules {
        owner_workflows: vec!["OwnerWorkbench".into()],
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
                {"path": path, "kind": "home-directory", "detail": ""},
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
            "internalservice/AGENTS.md: home-directory",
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

    let kind = "home-directory";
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
            "notes.md: home-directory",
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
