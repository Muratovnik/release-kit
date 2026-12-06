//! Unit tests of the guard checks. The hook bytes come from the reference:
//! `crates/conformance/guards/` holds what its `protect install` wrote, kept as those
//! bytes. Where a test says "the reference answered", the expectation is what the
//! reference 0.37.0 returned for the same input.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::json;

use super::*;
use crate::config;

const PRE_PUSH: &str = include_str!("../../../conformance/guards/pre-push");
const PRE_PUSH_V2: &str = include_str!("../../../conformance/guards/pre-push-v2");
const COMMIT_MSG: &str = include_str!("../../../conformance/guards/commit-msg");

/// The pins the files of `guards/` carry, as placeholders.
fn placeholder_pins() -> Vec<(String, String)> {
    [
        ("relkit.toml", "${sha256:relkit.toml}"),
        (".github/relkit.pyz", "${sha256:.github/relkit.pyz}"),
        (".betterleaks.toml", ""),
    ]
    .map(|(path, digest)| (path.to_owned(), digest.to_owned()))
    .to_vec()
}

/// A guard file of `guards/` with its placeholders replaced by `pins`.
fn installed(template: &str, pins: &[(String, String)]) -> String {
    pins.iter()
        .fold(template.to_owned(), |text, (path, digest)| {
            text.replace(&format!("${{sha256:{path}}}"), digest)
        })
}

struct Repository {
    _directory: tempfile::TempDir,
    root: PathBuf,
}

impl Repository {
    /// A repository with `relkit.toml` and the projection, and no hook installed.
    fn new(relkit_toml: &str) -> Repository {
        let directory = tempfile::tempdir().expect("directory");
        let root = dunce::canonicalize(directory.path())
            .expect("canonical")
            .join("repository");
        std::fs::create_dir(&root).expect("repository");
        let output = git::run(&root, &["init", "-q"], None, &Cancel::new()).expect("git");
        assert!(output.success());
        let repository = Repository {
            _directory: directory,
            root,
        };
        repository.write("relkit.toml", relkit_toml.as_bytes());
        repository.write(PROJECTION_PATH, b"projection");
        repository
    }

    fn write(&self, relative: &str, bytes: &[u8]) {
        let path = repository_path(&self.root, relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("directories");
        std::fs::write(path, bytes).expect("write");
    }

    fn hook(&self, name: &str) -> PathBuf {
        self.root.join(".git").join("hooks").join(name)
    }

    fn config(&self) -> Config {
        config::load(&self.root).expect("relkit.toml")
    }

    fn pins(&self) -> Vec<(String, String)> {
        guarded_digests(&self.root, &self.config()).expect("digests")
    }

    /// Install `text` as the pre-push guard, executable.
    fn install(&self, text: &[u8]) {
        let path = self.hook("pre-push");
        std::fs::write(&path, text).expect("hook");
        make_executable(&path, true);
    }

    fn problem(&self) -> Option<String> {
        problem(&self.root, Ok(&self.config()))
    }
}

fn make_executable(path: &Path, executable: bool) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if executable { 0o755 } else { 0o644 };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("mode");
    }
    #[cfg(not(unix))]
    let _ = (path, executable);
}

const RELEASE: &str = r#"[exposure]

[release]
version_file = "VERSION"
version_pattern = '^([0-9.]+)$'
assets = []
checks = [["make", "check"]]
smoke = [["make", "smoke"]]
smoke_platforms = ["linux"]
workflow = ".github/workflows/release.yml"
repository = "o/r"
required_jobs = ["b"]
"#;

#[test]
fn the_expected_hooks_are_the_bytes_the_reference_writes() {
    assert_eq!(hook_content(&placeholder_pins()), PRE_PUSH);
    assert_eq!(commit_hook_content(), COMMIT_MSG);
}

#[test]
fn the_guarded_inputs_are_the_policy_the_projection_the_secret_policy_and_the_workflow() {
    // The reference answered ['relkit.toml', '.github/relkit.pyz', '.betterleaks.toml',
    // '.github/workflows/release.yml'], the secret policy alone optional.
    let repository = Repository::new(RELEASE);
    let config = repository.config();
    assert_eq!(
        guarded_inputs(&config),
        [
            "relkit.toml",
            ".github/relkit.pyz",
            ".betterleaks.toml",
            ".github/workflows/release.yml"
        ]
    );
    assert!(optional(&config, ".betterleaks.toml"));
    assert!(!optional(&config, ".github/workflows/release.yml"));
    let refused = guarded_digests(&repository.root, &config).expect_err("no workflow file");
    let workflow = repository_path(&repository.root, ".github/workflows/release.yml");
    assert_eq!(
        refused,
        format!(
            "guarded publication input is unavailable: {}; create it or change the \
             relkit.toml setting that names .github/workflows/release.yml",
            workflow.display()
        )
    );
    let plain = Repository::new("[exposure]\n");
    assert_eq!(
        guarded_inputs(&plain.config()),
        ["relkit.toml", ".github/relkit.pyz", ".betterleaks.toml"]
    );
}

#[test]
fn a_policy_that_did_not_load_leaves_an_installed_guard_unverifiable() {
    let repository = Repository::new(RELEASE);
    repository.write(".github/workflows/release.yml", b"on: push\n");
    // Without a guard the missing hook is the problem, as the reference reads the hook
    // before it loads the policy.
    assert!(
        problem(&repository.root, Err("exclude must be a list of strings"))
            .expect("not installed")
            .starts_with("owner pre-push guard is not installed at ")
    );
    let intact = hook_content(&repository.pins());
    repository.install(intact.as_bytes());
    assert_eq!(repository.problem(), None);
    assert_eq!(
        problem(&repository.root, Err("exclude must be a list of strings")).as_deref(),
        Some("owner pre-push guard cannot be verified: exclude must be a list of strings")
    );
}

#[test]
fn an_intact_guard_passes_whatever_its_line_endings_and_pin_order() {
    let repository = Repository::new(RELEASE);
    repository.write(".github/workflows/release.yml", b"on: push\n");
    let pins = repository.pins();
    let intact = hook_content(&pins);
    repository.install(intact.as_bytes());
    assert_eq!(repository.problem(), None);
    // The reference answered None for each: text mode reads CRLF and CR as LF, and the
    // same pins in another order are still enforced.
    repository.install(intact.replace('\n', "\r\n").as_bytes());
    assert_eq!(repository.problem(), None);
    repository.install(intact.replace('\n', "\r").as_bytes());
    assert_eq!(repository.problem(), None);
    let reversed: Vec<_> = pins.iter().rev().cloned().collect();
    repository.install(hook_content(&reversed).as_bytes());
    assert_eq!(repository.problem(), None);
}

#[test]
fn a_changed_set_of_pins_names_each_input_that_is_not_pinned_or_not_guarded() {
    let repository = Repository::new(RELEASE);
    repository.write(".github/workflows/release.yml", b"on: push\n");
    let pins = repository.pins();
    let mut fewer: Vec<_> = pins
        .iter()
        .filter(|(path, _)| path != ".github/workflows/release.yml")
        .cloned()
        .collect();
    fewer.push(("old.toml".to_owned(), "0".repeat(64)));
    repository.install(hook_content(&fewer).as_bytes());
    let workflow = &pins[3].1;
    // The reference answered this message for the same pins, naming its own `relkit`
    // commands where this one names the zipapp's, which work in a tree on the zipapp
    // layout (DIFFERENCES.md, dx-guard-7).
    assert_eq!(
        repository.problem().expect("drifted"),
        format!(
            "owner pre-push guard has drifted: {}\n  .github/workflows/release.yml: pinned \
             <not pinned> -> current {workflow}\n  old.toml: pinned {} -> current <not \
             guarded>\nReview these exact inputs and obtain any project-required hook \
             permission; then run `python .github/relkit.pyz update --refresh-guard` (or \
             `python .github/relkit.pyz protect install`).",
            repository.hook("pre-push").display(),
            "0".repeat(64)
        )
    );
}

#[test]
fn only_the_current_template_with_canonical_pins_is_an_intact_guard() {
    let repository = Repository::new("[exposure]\n");
    let pins = repository.pins();
    let not_intact = format!(
        "owner pre-push guard has drifted: {path}; pre-push hook {path} is not an intact \
         supported release-kit guard template; review it, then run `python \
         .github/relkit.pyz protect install`; manual owner review is required",
        path = repository.hook("pre-push").display()
    );
    // The previous template with the current pins: the reference still accepts it.
    repository.install(installed(PRE_PUSH_V2, &pins).as_bytes());
    assert_eq!(repository.problem().as_deref(), Some(not_intact.as_str()));
    // The control: the current template from the same pins.
    repository.install(installed(PRE_PUSH, &pins).as_bytes());
    assert_eq!(repository.problem(), None);
    // The reference answered "not intact" for each of these.
    let current = installed(PRE_PUSH, &pins);
    let double_quoted = current.replace('\'', "\"");
    let upper: Vec<_> = pins
        .iter()
        .map(|(path, digest)| (path.clone(), digest.to_uppercase()))
        .collect();
    let two_lines = current.replace("root = pathlib", "expected = {}\nroot = pathlib");
    for text in [double_quoted, hook_content(&upper), two_lines] {
        repository.install(text.as_bytes());
        assert_eq!(repository.problem().as_deref(), Some(not_intact.as_str()));
    }
    // A byte that is not UTF-8 inside the marker line leaves the hook without the marker,
    // so both installations refuse to replace it, as one release-kit did not write.
    let mut bytes = current.into_bytes();
    bytes.insert(20, 0xff);
    repository.install(&bytes);
    assert_eq!(
        repository.problem(),
        Some(not_intact.replace(
            "review it, then run",
            "release-kit did not write it, so the installation refuses to replace it: move \
             it aside or fold its checks into a compatible dispatcher, then run"
        ))
    );
}

#[test]
fn pins_of_any_path_read_back_as_repr_wrote_them() {
    // The reference wrote {"it's": '', 'tab\t"q"': ''} for these keys.
    let pins = vec![
        ("it's".to_owned(), String::new()),
        ("tab\t\"q\"".to_owned(), String::new()),
        ("caf\u{e9}\u{85}".to_owned(), "a".repeat(64)),
    ];
    let written = pins_repr(&pins);
    assert!(
        written.starts_with("{\"it's\": '', 'tab\\t\"q\"': ''"),
        "{written}"
    );
    assert_eq!(parse_pins(&written), Some(pins));
    assert_eq!(parse_pins("{}"), Some(Vec::new()));
    for refused in [
        "{'a': 'b', 'a': 'c'}",
        "{'a': 'b'} ",
        "{'a':'b'}",
        "{'a': 'b'",
        "{'\\q': ''}",
    ] {
        assert_eq!(parse_pins(refused), None, "{refused}");
    }
}

#[cfg(unix)]
#[test]
fn a_guard_that_is_not_executable_fails() {
    let repository = Repository::new("[exposure]\n");
    repository.install(hook_content(&repository.pins()).as_bytes());
    make_executable(&repository.hook("pre-push"), false);
    assert_eq!(
        repository.problem().expect("not executable"),
        format!(
            "owner pre-push guard is not executable: {}; run `python .github/relkit.pyz \
             protect install`",
            repository.hook("pre-push").display()
        )
    );
}

#[cfg(unix)]
#[test]
fn a_commit_guard_or_dispatcher_that_is_not_executable_is_named() {
    let repository = Repository::new("[exposure]\n");
    let commit = repository.hook("commit-msg");
    std::fs::write(&commit, commit_hook_content()).expect("hook");
    std::fs::write(commit.with_file_name(COMMIT_COPY), b"copy").expect("copy");
    make_executable(&commit, false);
    assert_eq!(
        commit_guard_problem(&repository.root).expect("not executable"),
        format!(
            "owner commit guard is not executable: {}; run `python .github/relkit.pyz \
             protect install`",
            commit.display()
        )
    );
    make_executable(&commit, true);
    assert_eq!(commit_guard_problem(&repository.root), None);
    let dispatcher = repository.root.join(".git").join("dispatch");
    std::fs::create_dir(&dispatcher).expect("dispatcher");
    let effective = dispatcher.join("commit-msg");
    std::fs::write(
        &effective,
        format!("#!/bin/sh\n{COMMIT_DISPATCHER_MARKER}\n"),
    )
    .expect("write");
    make_executable(&effective, false);
    let hooks_path = dispatcher.to_string_lossy().into_owned();
    let configured = git::run(
        &repository.root,
        &["config", "core.hooksPath", &hooks_path],
        None,
        &Cancel::new(),
    )
    .expect("git");
    assert!(configured.success());
    assert_eq!(
        commit_guard_problem(&repository.root).expect("dispatcher"),
        format!(
            "compatible commit-msg dispatcher is not executable: {}; Git may never run the \
             commit guard at {}",
            effective.display(),
            commit.display()
        )
    );
}

#[test]
fn a_dispatcher_is_judged_by_its_marker_line_even_when_it_is_not_utf8() {
    // DIFFERENCES.md d8: the reference stops with a decoding error here.
    let repository = Repository::new("[exposure]\n");
    repository.install(hook_content(&repository.pins()).as_bytes());
    let dispatcher = repository.root.join(".git").join("dispatch");
    std::fs::create_dir(&dispatcher).expect("dispatcher");
    let effective = dispatcher.join("pre-push");
    let mut text = format!("#!/bin/sh\n{COMPATIBLE_DISPATCHER_MARKER}\n").into_bytes();
    text.extend_from_slice(b"# \xff\n");
    std::fs::write(&effective, &text).expect("write");
    make_executable(&effective, true);
    let hooks_path = dispatcher.to_string_lossy().into_owned();
    let configured = git::run(
        &repository.root,
        &["config", "core.hooksPath", &hooks_path],
        None,
        &Cancel::new(),
    )
    .expect("git");
    assert!(configured.success());
    assert_eq!(repository.problem(), None);
    // The control: without the marker line the same bytes are not a dispatcher.
    std::fs::write(&effective, b"#!/bin/sh\n# \xff\n").expect("write");
    assert_eq!(
        repository.problem().expect("not a dispatcher"),
        format!(
            "effective pre-push hook is not a compatible repository dispatcher: {}; \
             expected `{COMPATIBLE_DISPATCHER_MARKER}`",
            effective.display()
        )
    );
}

#[test]
fn an_own_commit_hook_that_runs_the_audit_is_accepted() {
    let repository = Repository::new("[exposure]\n");
    let commit = repository.hook("commit-msg");
    std::fs::write(
        &commit,
        "#!/bin/sh\nrelkit audit --commit --owner --message \"$1\"\n",
    )
    .expect("hook");
    make_executable(&commit, true);
    assert_eq!(commit_guard_problem(&repository.root), None);
    std::fs::write(&commit, "#!/bin/sh\nexit 0\n").expect("hook");
    assert_eq!(
        commit_guard_problem(&repository.root).expect("not checked"),
        format!(
            "commit-msg hook {} does not run `relkit audit --commit`; commits are not \
             checked against the owner policy",
            commit.display()
        )
    );
    std::fs::remove_file(&commit).expect("remove");
    assert_eq!(
        commit_guard_problem(&repository.root).expect("missing"),
        format!(
            "owner commit guard is not installed at {}; run `python .github/relkit.pyz \
             protect install`",
            commit.display()
        )
    );
}

#[test]
fn the_findings_join_the_audit_as_the_reference_reports_them() {
    let mut failures = vec!["README.md: private-value".to_owned()];
    let mut report = Report::default();
    let said = std::cell::RefCell::new(Vec::new());
    let checked = Checked {
        sandbox: false,
        failure: Some("owner pre-push guard is not installed".into()),
        commit_warning: Some("owner commit guard has drifted".into()),
    };
    checked.join(&mut failures, &mut report, |line| {
        said.borrow_mut().push(line.to_owned())
    });
    assert_eq!(
        failures,
        [
            "README.md: private-value",
            "owner pre-push guard is not installed"
        ]
    );
    assert_eq!(
        report.warnings,
        [json!({"code": "commit_guard", "message": "owner commit guard has drifted"})]
    );
    assert_eq!(
        *said.borrow(),
        ["relkit audit: owner commit guard has drifted"]
    );
    assert!(!report.data.contains_key("sandbox"));

    let mut report = Report::default();
    let sandbox = Checked {
        sandbox: true,
        ..Checked::default()
    };
    sandbox.join(&mut Vec::new(), &mut report, |_| {});
    assert_eq!(report.data["sandbox"], true);
    assert_eq!(
        report.warnings,
        [json!({
            "code": "guards_not_checked",
            "message": "sandbox: this checkout's pre-push and commit guards were not checked; \
                        the verdict covers its content only"
        })]
    );
}

#[test]
fn only_the_owner_audit_checks_the_guards_and_the_sandbox_checks_none() {
    // No guard is installed: --owner fails and warns, a plain audit and --sandbox do not.
    let repository = Repository::new("[exposure]\n");
    let config = repository.config();
    assert_eq!(
        check(&repository.root, Ok(&config), false, false),
        Checked::default()
    );
    let sandbox = check(&repository.root, Ok(&config), true, true);
    assert_eq!(
        sandbox,
        Checked {
            sandbox: true,
            ..Checked::default()
        }
    );
    let owner = check(&repository.root, Ok(&config), true, false);
    assert!(
        owner.failure.is_some() && owner.commit_warning.is_some(),
        "{owner:?}"
    );
}

/// A stored ZIP archive of `entries`.
fn zipped(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, bytes) in entries {
        writer.start_file(*name, options).expect("entry");
        writer.write_all(bytes).expect("bytes");
    }
    writer.finish().expect("archive").into_inner()
}

const ENTRY: (&str, &[u8]) = (
    "__main__.py",
    b"from releasekit.cli import main\nraise SystemExit(main())\n",
);
const INIT: (&str, &[u8]) = (
    "releasekit/__init__.py",
    b"\"\"\"Doc.\"\"\"\n\n__version__ = \"0.34.1\"\n",
);
const CLI: (&str, &[u8]) = ("releasekit/cli.py", b"");

#[test]
fn a_release_kit_zipapp_declares_its_version_and_anything_else_has_none() {
    // The reference answered 0.34.1 for the first two and refused each of the others.
    let build = (
        "releasekit/build.json",
        &br#"{"schema": 1, "version": "0.34.1", "repository": "o/r"}"#[..],
    );
    assert_eq!(
        distribution::version(&zipped(&[ENTRY, INIT, CLI])).as_deref(),
        Some("0.34.1")
    );
    assert_eq!(
        distribution::version(&zipped(&[ENTRY, INIT, CLI, build])).as_deref(),
        Some("0.34.1")
    );
    let mismatch = (
        "releasekit/build.json",
        &br#"{"schema": 1, "version": "0.34.0"}"#[..],
    );
    let refused: [Vec<(&str, &[u8])>; 7] = [
        vec![ENTRY, INIT, CLI, ("README.md", b"x")],
        vec![ENTRY, INIT, CLI, ("releasekit/", b"")],
        vec![("__main__.py", b"x"), INIT, CLI],
        vec![ENTRY, INIT],
        vec![
            ENTRY,
            (
                "releasekit/__init__.py",
                b"__version__ = \"1.0.0\"\n__version__ = \"1.0.1\"\n",
            ),
            CLI,
        ],
        vec![
            ENTRY,
            ("releasekit/__init__.py", b"__version__ = \"1.0\"\n"),
            CLI,
        ],
        vec![ENTRY, INIT, CLI, mismatch],
    ];
    for entries in refused {
        let names: Vec<&str> = entries.iter().map(|(name, _)| *name).collect();
        assert_eq!(distribution::version(&zipped(&entries)), None, "{names:?}");
    }
    let mut corrupt = zipped(&[ENTRY, INIT, CLI]);
    let at = corrupt
        .windows(6)
        .position(|window| window == b"0.34.1")
        .expect("version bytes");
    corrupt[at] = b'9';
    assert_eq!(distribution::version(&corrupt), None);
    assert_eq!(distribution::version(b"projection"), None);
    assert!(distribution::older("0.33.9", COMMIT_AUDIT_VERSION));
    assert!(!distribution::older("0.34.0", COMMIT_AUDIT_VERSION));
    assert!(!distribution::older("1.0.0", COMMIT_AUDIT_VERSION));
}
