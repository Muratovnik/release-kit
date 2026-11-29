//! Unit tests of the move's record and lists, for what a case cannot isolate: the
//! record's bytes in both states, the entry a later move adds, which hook bytes it keeps,
//! taking it back, and the lists with the total size of the Python update's backups.

use std::path::PathBuf;

use super::*;
use crate::guard::{COMMIT_COPY, COMMIT_MARKER, MARKER};
use crate::process::Cancel;
use crate::update::Tree;

fn digest(character: char) -> String {
    character.to_string().repeat(64)
}

fn tree_entry(worktree: &str) -> TreeEntry {
    TreeEntry {
        worktree: worktree.to_owned(),
        time: "2026-11-29T10:00:00Z".to_owned(),
        head: "a".repeat(40),
        files: vec![
            FileState {
                path: ".github/relkit.pyz".to_owned(),
                present: true,
                mode: Some("100644".to_owned()),
                blob: Some("b".repeat(40)),
                sha256: Some(digest('c')),
            },
            FileState {
                path: ".github/relkit.pin".to_owned(),
                present: false,
                mode: None,
                blob: None,
                sha256: None,
            },
        ],
        written: vec![".github/relkit.pin".to_owned()],
        removed: vec![".github/relkit.pyz".to_owned()],
    }
}

fn repository() -> Repository {
    Repository {
        hooks: vec![
            HookState::of(
                "pre-push",
                Some(b"v3".to_vec()),
                Some("755".to_owned()),
                None,
                None,
            ),
            HookState::of("commit-msg", None, None, None, None),
            HookState::of(
                COMMIT_COPY,
                Some(b"zipapp".to_vec()),
                Some("644".to_owned()),
                Some("d".repeat(40).as_str()),
                Some("d".repeat(40).as_str()),
            ),
        ],
        hooks_path: "/repo/.git/hooks".to_owned(),
        core_hooks_path: None,
        written: vec!["/repo/.git/hooks/relkit-guard".to_owned()],
        removed: vec!["/repo/.git/hooks/relkit-commit-guard.pyz".to_owned()],
    }
}

#[test]
fn the_record_of_a_first_move_is_written_pending_and_then_says_moved() {
    let record = first_record("2026-11-29T10:00:00Z", &tree_entry("/repo"), &repository());
    let expected = format!(
        r#"{{
  "format": 1,
  "state": "pending",
  "time": "2026-11-29T10:00:00Z",
  "tool_version": "{VERSION}",
  "hooks_path": "/repo/.git/hooks",
  "core_hooks_path": null,
  "hooks": {{
    "pre-push": {{
      "present": true,
      "mode": "755",
      "sha256": "{v3}",
      "blob": null,
      "saved": "hooks/pre-push"
    }},
    "commit-msg": {{
      "present": false,
      "mode": null,
      "sha256": null,
      "blob": null,
      "saved": null
    }},
    "relkit-commit-guard.pyz": {{
      "present": true,
      "mode": "644",
      "sha256": "{zipapp}",
      "blob": "{blob}",
      "saved": null
    }}
  }},
  "written": [
    "/repo/.git/hooks/relkit-guard"
  ],
  "removed": [
    "/repo/.git/hooks/relkit-commit-guard.pyz"
  ],
  "trees": [
    {{
      "worktree": "/repo",
      "state": "pending",
      "time": "2026-11-29T10:00:00Z",
      "tool_version": "{VERSION}",
      "head": "{head}",
      "files": [
        {{
          "path": ".github/relkit.pyz",
          "present": true,
          "mode": "100644",
          "blob": "{pyz_blob}",
          "sha256": "{pyz}"
        }},
        {{
          "path": ".github/relkit.pin",
          "present": false,
          "mode": null,
          "blob": null,
          "sha256": null
        }}
      ],
      "written": [
        ".github/relkit.pin"
      ],
      "removed": [
        ".github/relkit.pyz"
      ]
    }}
  ]
}}
"#,
        v3 = hex_digest(b"v3"),
        zipapp = hex_digest(b"zipapp"),
        blob = "d".repeat(40),
        head = "a".repeat(40),
        pyz_blob = "b".repeat(40),
        pyz = digest('c'),
    );
    assert_eq!(String::from_utf8(text(&record)).expect("UTF-8"), expected);

    let written = vec![
        "/repo/.git/hooks/relkit-guard".to_owned(),
        "/repo/.git/hooks/pre-push".to_owned(),
    ];
    let moved = finished(&record, "/repo", Some((&written, &[])));
    let expected_moved = expected
        .replace("\"state\": \"pending\"", "\"state\": \"moved\"")
        .replace(
            "  \"written\": [\n    \"/repo/.git/hooks/relkit-guard\"\n  ],\n  \"removed\": [\n    \"/repo/.git/hooks/relkit-commit-guard.pyz\"\n  ],",
            "  \"written\": [\n    \"/repo/.git/hooks/relkit-guard\",\n    \"/repo/.git/hooks/pre-push\"\n  ],\n  \"removed\": [],",
        );
    assert_ne!(expected_moved, expected, "the replacement applied");
    assert_eq!(
        String::from_utf8(text(&moved)).expect("UTF-8"),
        expected_moved
    );
    assert_eq!(moved["trees"][0]["state"], "moved");
}

#[test]
fn a_later_move_adds_only_its_tree_and_a_tree_moved_again_replaces_its_entry() {
    let first = finished(
        &first_record("2026-11-29T10:00:00Z", &tree_entry("/repo"), &repository()),
        "/repo",
        None,
    );
    let later = with_tree(&first, &tree_entry("/repo-release")).expect("added");
    assert_eq!(later["state"], "pending");
    let trees = later["trees"].as_array().expect("trees");
    assert_eq!(trees.len(), 2);
    assert_eq!(
        trees[0], first["trees"][0],
        "the first tree's entry is kept as it was"
    );
    assert_eq!(trees[1]["worktree"], "/repo-release");
    assert_eq!(trees[1]["state"], "pending");
    for key in [
        "hooks",
        "hooks_path",
        "core_hooks_path",
        "written",
        "removed",
        "time",
        "format",
    ] {
        assert_eq!(later[key], first[key], "{key} stays the first move's");
    }
    let done = finished(&later, "/repo-release", None);
    assert_eq!(done["state"], "moved");
    assert_eq!(done["trees"][1]["state"], "moved");
    assert_eq!(
        done["written"], first["written"],
        "a later move leaves the hooks' part"
    );

    let again = with_tree(&done, &tree_entry("/repo")).expect("replaced");
    let worktrees: Vec<&str> = again["trees"]
        .as_array()
        .expect("trees")
        .iter()
        .map(|entry| entry["worktree"].as_str().expect("path"))
        .collect();
    assert_eq!(worktrees, ["/repo-release", "/repo"]);

    assert!(with_tree(&serde_json::json!({"state": "moved"}), &tree_entry("/x")).is_err());
}

#[test]
fn the_record_keeps_the_hooks_bytes_and_the_copys_only_when_git_does_not_hold_them() {
    let hook = HookState::of("pre-push", Some(b"#!/bin/sh\n".to_vec()), None, None, None);
    assert_eq!(hook.saved.as_deref(), Some("hooks/pre-push"));
    assert_eq!(hook.bytes.as_deref(), Some(&b"#!/bin/sh\n"[..]));
    assert_eq!(hook.blob, None);
    assert_eq!(hook.sha256, Some(hex_digest(b"#!/bin/sh\n")));

    // A hook is kept even when its bytes happen to be a blob: only the copy is named so.
    let hook = HookState::of(
        "commit-msg",
        Some(b"x".to_vec()),
        None,
        Some("e"),
        Some("e"),
    );
    assert_eq!(hook.saved.as_deref(), Some("hooks/commit-msg"));
    assert_eq!(hook.blob, None);

    let held = HookState::of(
        COMMIT_COPY,
        Some(b"zip".to_vec()),
        None,
        Some("e"),
        Some("e"),
    );
    assert_eq!(held.blob.as_deref(), Some("e"));
    assert_eq!((held.saved, held.bytes), (None, None));

    for (copy, tree) in [(Some("f"), Some("e")), (Some("f"), None), (None, Some("e"))] {
        let kept = HookState::of(COMMIT_COPY, Some(b"zip".to_vec()), None, copy, tree);
        assert_eq!(kept.blob, None, "{copy:?} {tree:?}");
        assert_eq!(kept.saved.as_deref(), Some("hooks/relkit-commit-guard.pyz"));
        assert_eq!(kept.bytes.as_deref(), Some(&b"zip"[..]));
    }

    let absent = HookState::of(COMMIT_COPY, None, Some("644".to_owned()), None, None);
    assert!(!absent.present);
    assert_eq!(
        (absent.mode, absent.sha256, absent.saved),
        (None, None, None)
    );
}

struct Repo {
    _directory: tempfile::TempDir,
    root: PathBuf,
}

impl Repo {
    fn new() -> Repo {
        let directory = tempfile::tempdir().expect("directory");
        let root = dunce::canonicalize(directory.path()).expect("canonical");
        let repo = Repo {
            _directory: directory,
            root,
        };
        repo.git(&["init", "-q", "-b", "main"]);
        repo.git(&["config", "core.autocrlf", "false"]);
        repo
    }

    fn git(&self, arguments: &[&str]) -> String {
        let output = crate::git::run(&self.root, arguments, None, &Cancel::new()).expect("git");
        assert!(
            output.success(),
            "git {arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn write(&self, relative: &str, bytes: &[u8]) {
        let path = path_in(&self.root, relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("directories");
        std::fs::write(path, bytes).expect("write");
    }

    fn commit(&self) {
        self.git(&["add", "-A"]);
        self.git(&[
            "-c",
            "user.name=Example",
            "-c",
            "user.email=example@example.invalid",
            "commit",
            "-q",
            "--no-verify",
            "-m",
            "build: start",
        ]);
    }

    fn plan(&self, cancel: &Cancel) -> Planned {
        let tree = Tree {
            root: &self.root,
            common: self.root.join(".git"),
            cancel,
        };
        plan(
            &tree,
            vec![".github/relkit.pin".to_owned()],
            vec![".github/relkit.pyz".to_owned()],
            vec![],
            vec![],
        )
        .unwrap_or_else(|stop| panic!("planned: {stop:?}"))
    }
}

#[test]
fn a_first_move_names_the_copy_by_its_blob_when_it_is_the_trees_zipapp_and_keeps_it_else() {
    let repo = Repo::new();
    repo.write(".github/relkit.pyz", b"PK zipapp bytes");
    repo.write("README.md", b"Run `python .github/relkit.pyz audit`.\n");
    repo.commit();
    repo.write(".git/hooks/pre-push", b"#!/bin/sh\n# v3\n");
    repo.write(".git/hooks/relkit-commit-guard.pyz", b"PK zipapp bytes");
    let cancel = Cancel::new();

    let planned = repo.plan(&cancel);
    assert!(planned.first());
    let blob = repo
        .git(&["rev-parse", "HEAD:.github/relkit.pyz"])
        .trim()
        .to_owned();
    let pyz = &planned.tree.files[0];
    assert_eq!(pyz.path, ".github/relkit.pyz");
    assert_eq!(pyz.blob.as_deref(), Some(blob.as_str()));
    assert_eq!(pyz.mode.as_deref(), Some("100644"));
    assert_eq!(pyz.sha256, Some(hex_digest(b"PK zipapp bytes")));
    assert!(!planned.tree.files[1].present, "no pin yet");
    let hooks = &planned.repository.as_ref().expect("first").hooks;
    let copy = hooks
        .iter()
        .find(|hook| hook.name == COMMIT_COPY)
        .expect("copy");
    assert_eq!(copy.blob.as_deref(), Some(blob.as_str()));
    assert_eq!(copy.saved, None);
    let pre_push = hooks
        .iter()
        .find(|hook| hook.name == "pre-push")
        .expect("hook");
    assert_eq!(pre_push.saved.as_deref(), Some("hooks/pre-push"));
    assert!(
        !hooks
            .iter()
            .any(|hook| hook.name == "commit-msg" && hook.present)
    );
    assert_eq!(planned.lists.mentions, ["README.md"]);

    // A copy Git does not hold, such as one taken from an older zipapp, is kept.
    repo.write(".git/hooks/relkit-commit-guard.pyz", b"PK older zipapp");
    let planned = repo.plan(&cancel);
    let hooks = &planned.repository.as_ref().expect("first").hooks;
    let copy = hooks
        .iter()
        .find(|hook| hook.name == COMMIT_COPY)
        .expect("copy");
    assert_eq!(copy.blob, None);
    assert_eq!(copy.saved.as_deref(), Some("hooks/relkit-commit-guard.pyz"));
    assert_eq!(copy.bytes.as_deref(), Some(&b"PK older zipapp"[..]));

    // Written, the record holds both; taken back, nothing of it is left.
    let pending = write_pending(&planned).unwrap_or_else(|stop| panic!("written: {stop:?}"));
    let directory = repo.root.join(".git").join(DIRECTORY);
    assert_eq!(
        std::fs::read(directory.join("hooks").join(COMMIT_COPY)).expect("kept"),
        b"PK older zipapp"
    );
    assert_eq!(
        std::fs::read(directory.join("hooks").join("pre-push")).expect("kept"),
        b"#!/bin/sh\n# v3\n"
    );
    let written: Value =
        serde_json::from_slice(&std::fs::read(directory.join(RECORD)).expect("record"))
            .expect("JSON");
    assert_eq!(written["state"], "pending");
    pending.discard().expect("discarded");
    assert!(!directory.exists(), "the record's directory is gone");
}

#[test]
fn a_later_moves_discard_puts_the_earlier_record_back() {
    let repo = Repo::new();
    repo.write(".github/relkit.pyz", b"PK");
    repo.commit();
    let directory = repo.root.join(".git").join(DIRECTORY);
    let earlier = text(&finished(
        &first_record(
            "2026-11-29T10:00:00Z",
            &tree_entry("/elsewhere"),
            &repository(),
        ),
        "/elsewhere",
        None,
    ));
    repo.write(".git/relkit-pyz-layout/record.json", &earlier);
    let cancel = Cancel::new();
    let planned = repo.plan(&cancel);
    assert!(!planned.first());
    assert!(
        planned.repository.is_none(),
        "the hooks are not recorded again"
    );
    let pending = write_pending(&planned).unwrap_or_else(|stop| panic!("written: {stop:?}"));
    let during: Value =
        serde_json::from_slice(&std::fs::read(directory.join(RECORD)).expect("record"))
            .expect("JSON");
    assert_eq!(during["state"], "pending");
    assert_eq!(during["trees"].as_array().expect("trees").len(), 2);
    pending.discard().expect("discarded");
    assert_eq!(
        std::fs::read(directory.join(RECORD)).expect("record"),
        earlier
    );
}

#[test]
fn the_lists_name_the_python_update_with_its_total_size_and_the_hooks_that_call_the_zipapp() {
    let directory = tempfile::tempdir().expect("directory");
    let common = directory.path();
    let write = |relative: &str, bytes: &[u8]| {
        let path = path_in(common, relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("directories");
        std::fs::write(path, bytes).expect("write");
    };
    write("relkit-update.json", br#"{"state": "installed"}"#);
    write("relkit-update-b/relkit.pyz", &[0; 10]);
    write("relkit-update-b/pre-push", &[0; 5]);
    write("relkit-update-a/relkit.pyz", &[0; 7]);
    write("relkit-update-a/nested/x", &[0; 3]);
    // Neither is a backup: a file, and the lock beside the receipt.
    write("relkit-update-c", &[0; 100]);
    write("relkit-update.lock", &[0; 100]);

    let found = python_update(common).expect("listed");
    assert_eq!(found.receipt, Some(common.join("relkit-update.json")));
    let backups: Vec<(PathBuf, u64)> = vec![
        (common.join("relkit-update-a"), 10),
        (common.join("relkit-update-b"), 15),
    ];
    assert_eq!(found.backups, backups);
    assert_eq!(found.size(), 25);
    let lists = Lists {
        python: found,
        mentions: vec!["README.md".to_owned()],
    };
    assert_eq!(lists.json()["python_update"]["size"], 25);
    assert_eq!(lists.json()["python_update"]["backups"][1]["size"], 15);
    let lines = lists.lines();
    assert_eq!(lines.len(), 2);
    assert!(
        lines[0].contains("2 backup(s) relkit-update-* of 25 bytes in total"),
        "{}",
        lines[0]
    );
    assert!(lines[1].ends_with("relkit.pyz: README.md"), "{}", lines[1]);
    assert_eq!(
        python_update(&common.join("relkit-update-a"))
            .expect("empty")
            .size(),
        0
    );

    write(
        "hooks/pre-push",
        format!("{MARKER}\npython .github/relkit.pyz\n").as_bytes(),
    );
    write(
        "hooks/commit-msg",
        format!("{COMMIT_MARKER}\n{COMMIT_COPY}\n").as_bytes(),
    );
    write(
        "hooks/post-merge",
        b"#!/bin/sh\npython .github/relkit.pyz audit\n",
    );
    write("hooks/post-checkout", b"#!/bin/sh\necho checked out\n");
    write("hooks/pre-commit.sample", b"python .github/relkit.pyz\n");
    write(&format!("hooks/{COMMIT_COPY}"), b"relkit.pyz");
    write(
        "dispatcher/commit-msg",
        format!("exec \"$common/hooks/{COMMIT_COPY}\"\n").as_bytes(),
    );
    let hooks = foreign_hooks(&[
        common.join("hooks"),
        common.join("dispatcher"),
        common.join("none"),
    ]);
    assert_eq!(
        hooks,
        [
            common.join("hooks").join("post-merge"),
            common.join("dispatcher").join("commit-msg")
        ]
    );

    assert_eq!(
        grep_paths(
            b"README.md\0.github/relkit.pyz\0tools/package.py\0",
            &[".github/relkit.pyz"]
        ),
        ["README.md", "tools/package.py"]
    );
    assert!(grep_paths(b"", &[]).is_empty());
}

#[test]
fn index_entries_give_each_paths_mode_and_blob() {
    let listed = format!(
        "100644 {} 0\t.github/relkit.pyz\0100755 {} 0\t.github/relkit\0",
        "a".repeat(40),
        "b".repeat(40)
    );
    assert_eq!(
        index_entries(listed.as_bytes()),
        [
            (
                ".github/relkit.pyz".to_owned(),
                "100644".to_owned(),
                "a".repeat(40)
            ),
            (
                ".github/relkit".to_owned(),
                "100755".to_owned(),
                "b".repeat(40)
            ),
        ]
    );
}
