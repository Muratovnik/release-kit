use std::cell::RefCell;

use super::*;

fn path_of(directories: &[&Path]) -> OsString {
    std::env::join_paths(directories).expect("a PATH")
}

/// A `heavy-gate.json` in `directory` with `text`.
fn entry(directory: &Path, text: &str) {
    std::fs::write(directory.join(HEAVY_GATE_ENTRY), text).expect("an entry");
}

/// An entry whose gate command is the existing file `program`.
fn usable_entry(directory: &Path) -> String {
    let program = directory.join("gate-program");
    std::fs::write(&program, b"").expect("a program");
    let program = program.to_string_lossy().into_owned();
    entry(
        directory,
        &serde_json::json!({"protocol": 1, "argv": [program, "--state", "s"]}).to_string(),
    );
    program
}

fn found(path: &OsStr) -> (Option<Vec<String>>, Vec<String>) {
    let mut said = Vec::new();
    let gate = heavy_gate(Some(path), &mut |line| said.push(line));
    (gate, said)
}

#[test]
fn the_gates_are_the_rust_gates_in_their_order() {
    let named: Vec<String> = GATES
        .iter()
        .map(|gate| match gate {
            Gate::Cargo(arguments) => format!("cargo {}", arguments.join(" ")),
            Gate::Notices => "notices".to_owned(),
        })
        .collect();
    assert_eq!(
        named,
        [
            "cargo fmt --check",
            "notices",
            "cargo clippy --all-targets --jobs={k} -- -D warnings",
            "cargo build -p relkit --bin relkit --jobs={k}",
            "cargo test --workspace --no-fail-fast --jobs={k}",
        ]
    );
}

#[test]
fn a_heavy_gate_goes_through_the_gate_with_its_kind_and_k_as_jobs() {
    let cargo = Path::new("/bin/cargo");
    let gate = ["gate".to_owned(), "--state".to_owned(), "s".to_owned()];
    let clippy = ["clippy", "--all-targets", JOBS, "--", "-D", "warnings"];

    let through = command_line(&clippy, cargo, Some(&gate));
    let expected: Vec<OsString> = [
        "gate",
        "--state",
        "s",
        "run",
        "--kind",
        "cargo-clippy",
        "--want",
        "8",
        "--",
        "/bin/cargo",
        "clippy",
        "--all-targets",
        JOBS,
        "--",
        "-D",
        "warnings",
    ]
    .map(OsString::from)
    .into();
    assert_eq!(through, expected);

    // Without the gate cargo runs with its own job count.
    let direct = command_line(&clippy, cargo, None);
    let expected: Vec<OsString> = [
        "/bin/cargo",
        "clippy",
        "--all-targets",
        "--",
        "-D",
        "warnings",
    ]
    .map(OsString::from)
    .into();
    assert_eq!(direct, expected);

    // A light gate never goes through it.
    let format = command_line(&["fmt", "--check"], cargo, Some(&gate));
    assert_eq!(format, ["/bin/cargo", "fmt", "--check"].map(OsString::from));
}

#[test]
fn every_heavy_gate_has_the_kind_the_rules_file_declares_for_its_command() {
    let rules = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.heavy-gate.toml"),
    )
    .expect("the rules file");
    let rules: toml::Table = toml::from_str(&rules).expect("TOML");
    let kinds = rules["kind"].as_array().expect("kinds");
    let heavy: Vec<&[&str]> = GATES
        .iter()
        .filter_map(|gate| match gate {
            Gate::Cargo(arguments) if arguments.contains(&JOBS) => Some(*arguments),
            _ => None,
        })
        .collect();
    assert_eq!(heavy.len(), 3);
    let mut names = Vec::new();
    for arguments in heavy {
        let name = kind(arguments).expect("a heavy gate has a kind");
        let [declared] = kinds
            .iter()
            .filter(|declared| declared["name"].as_str() == Some(name))
            .collect::<Vec<_>>()[..]
        else {
            panic!("one kind {name}");
        };
        // Each kind holds its own subcommand alone, so a build or a lint never shares the
        // profile of a whole test run.
        let command = format!("cargo {}", arguments[0]);
        let commands = declared["commands"].as_array().expect("commands");
        assert_eq!(
            commands
                .iter()
                .map(|held| held.as_str())
                .collect::<Vec<_>>(),
            [Some(command.as_str())],
            "{name} holds {command} alone"
        );
        names.push(name);
        let workers = declared["workers"].as_table().expect("workers");
        assert!(workers["min"].as_integer().expect("min") <= i64::from(CARGO_WANT));
        assert!(workers["max"].as_integer().expect("max") >= i64::from(CARGO_WANT));
        assert_eq!(declared["suggest"].as_str(), Some(JOBS));
    }
    assert_eq!(names, ["cargo-clippy", "cargo-build", "cargo"]);
    // This entry is the `integration` level, which takes its own leases.
    let [check] = kinds
        .iter()
        .filter(|declared| declared["name"].as_str() == Some("check"))
        .collect::<Vec<_>>()[..]
    else {
        panic!("one kind check");
    };
    let commands = check["commands"].as_array().expect("commands");
    assert_eq!(
        commands
            .iter()
            .map(|held| held.as_str())
            .collect::<Vec<_>>(),
        [Some("cargo xtask check")]
    );
    assert_eq!(check["self_gated"].as_bool(), Some(true));
    assert_eq!(check["level"].as_str(), Some("integration"));
}

#[test]
fn the_first_usable_gate_entry_on_path_decides() {
    let empty = tempfile::tempdir().expect("a directory");
    let installed = tempfile::tempdir().expect("a directory");
    let later = tempfile::tempdir().expect("a directory");
    let program = usable_entry(installed.path());
    usable_entry(later.path());

    let (gate, said) = found(&path_of(&[empty.path(), installed.path(), later.path()]));

    assert_eq!(
        gate,
        Some(vec![program, "--state".to_owned(), "s".to_owned()])
    );
    assert_eq!(said, Vec::<String>::new());
    assert_eq!(found(&path_of(&[empty.path()])), (None, vec![]));
    assert_eq!(heavy_gate(None, &mut |_| {}), None);
}

#[test]
fn an_entry_naming_another_systems_program_is_passed_over() {
    let foreign = tempfile::tempdir().expect("a directory");
    let installed = tempfile::tempdir().expect("a directory");
    let other = if cfg!(windows) {
        "/usr/bin/python3"
    } else {
        r"C:\Python315\python.exe"
    };
    entry(
        foreign.path(),
        &serde_json::json!({"protocol": 1, "argv": [other, "-I", "gate.py"]}).to_string(),
    );
    let program = usable_entry(installed.path());

    let (gate, said) = found(&path_of(&[foreign.path(), installed.path()]));
    assert_eq!(gate.expect("the usable one")[0], program);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains(other) && said[0].ends_with("passed over"),
        "{said:?}"
    );

    // Alone it leaves no gate.
    let (gate, said) = found(&path_of(&[foreign.path()]));
    assert_eq!(gate, None);
    assert_eq!(said.len(), 1);
}

#[test]
fn an_unusable_entry_is_reported_and_the_gates_run_without_the_gate() {
    for text in [
        "{not json",
        r#"{"protocol": 2, "argv": ["gate"]}"#,
        r#"{"protocol": 1, "argv": []}"#,
        r#"{"protocol": 1, "argv": ["gate", ""]}"#,
        r#"{"protocol": 1}"#,
        "[1]",
    ] {
        let broken = tempfile::tempdir().expect("a directory");
        let installed = tempfile::tempdir().expect("a directory");
        entry(broken.path(), text);
        usable_entry(installed.path());

        let (gate, said) = found(&path_of(&[broken.path(), installed.path()]));

        assert_eq!(gate, None, "{text}");
        assert_eq!(said.len(), 1, "{text}");
        assert!(said[0].contains("run without the gate"), "{said:?}");
    }
}

#[test]
fn the_tests_run_the_built_relkit_and_nothing_else_names_it() {
    let scratch = Path::new("/scratch");
    let relkit = Path::new("/target/debug/relkit");
    let archives = Path::new("/archives");
    let test = assignments(&["test", "--workspace", JOBS], scratch, relkit, archives);
    let lookup = |assigned: &[(&str, OsString)], name: &str| {
        assigned
            .iter()
            .find(|(variable, _)| *variable == name)
            .map(|(_, value)| value.clone())
    };
    assert_eq!(lookup(&test, UNDER_TEST), Some(relkit.into()));
    assert_eq!(lookup(&test, ENGINE_ARCHIVES), Some(archives.into()));
    // The temporary directory, the relkit under test and the archives, nothing that could
    // relax the suite.
    assert_eq!(test.len(), 5, "{test:?}");
    let clippy = assignments(&["clippy", JOBS], scratch, relkit, archives);
    assert_eq!(lookup(&clippy, ENGINE_ARCHIVES), None);
    assert_eq!(lookup(&clippy, UNDER_TEST), None);
    assert_eq!(clippy.len(), 3, "{clippy:?}");
    for assigned in [&test, &clippy] {
        for name in ["TMPDIR", "TEMP", "TMP"] {
            assert_eq!(lookup(assigned, name), Some(scratch.into()), "{name}");
        }
    }
}

#[test]
fn the_built_relkit_is_in_the_target_directory_cargo_uses() {
    let root = Path::new("/repository");
    let name = format!("relkit{}", std::env::consts::EXE_SUFFIX);
    assert_eq!(
        built(root, None, "relkit"),
        root.join("target/debug").join(&name)
    );
    assert_eq!(
        built(root, Some(OsStr::new("")), "relkit"),
        root.join("target/debug").join(&name)
    );
    assert_eq!(
        built(root, Some(OsStr::new("target/wsl")), "relkit"),
        root.join("target/wsl/debug").join(&name)
    );
    let elsewhere = std::env::temp_dir().join("elsewhere");
    assert_eq!(
        built(root, Some(elsewhere.as_os_str()), "relkit"),
        elsewhere.join("debug").join(&name)
    );
}

#[test]
fn the_variables_cargo_sets_for_this_program_are_removed() {
    let names = [
        "CARGO_MANIFEST_DIR",
        "CARGO_PKG_NAME",
        "CARGO_PKG_VERSION",
        "CARGO_PRIMARY_PACKAGE",
        "CARGO_HOME",
        "CARGO_TARGET_DIR",
        "PATH",
        "RELKIT_CACHE_DIR",
    ]
    .map(OsString::from);
    assert_eq!(
        set_by_cargo_run(names),
        [
            "CARGO_MANIFEST_DIR",
            "CARGO_PKG_NAME",
            "CARGO_PKG_VERSION",
            "CARGO_PRIMARY_PACKAGE"
        ]
        .map(OsString::from)
    );
}

/// Runs [`sequence`] over [`GATES`] with each gate's exit code from `codes`, gated as
/// `gated`; what ran, what was said and the check's exit code.
fn sequenced(codes: &[i32], gated: Option<&'static str>) -> (usize, Vec<String>, i32) {
    let ran = RefCell::new(0);
    let mut said = Vec::new();
    let code = sequence(
        &GATES,
        &mut |gate| {
            let mut ran = ran.borrow_mut();
            *ran += 1;
            Ran {
                label: format!("{gate:?}"),
                code: codes[*ran - 1],
                gated: match gate {
                    Gate::Cargo(arguments) => gated.and(kind(arguments)),
                    Gate::Notices => None,
                },
            }
        },
        &mut |line| said.push(line),
    );
    (ran.into_inner(), said, code)
}

#[test]
fn the_check_stops_at_the_first_failing_gate_with_its_exit_code() {
    let (ran, said, code) = sequenced(&[0; 5], None);
    assert_eq!((ran, code), (5, 0));
    assert_eq!(said.len(), 5);
    assert!(said.iter().all(|line| line.contains(": exit 0 after ")));

    let (ran, said, code) = sequenced(&[0, 1, 0, 0, 0], None);
    assert_eq!((ran, code), (2, 1));
    assert!(said[1].starts_with("Notices: exit 1 after "), "{said:?}");

    let (ran, _, code) = sequenced(&[0, 0, 0, 0, 101], None);
    assert_eq!((ran, code), (5, 101));
}

#[test]
fn a_refusal_of_the_gate_exits_75_and_names_the_kind() {
    let (ran, said, code) = sequenced(&[0, 0, NO_ROOM, 0, 0], Some("gated"));
    assert_eq!((ran, code), (3, NO_ROOM));
    assert!(
        said[3].starts_with("the heavy-process gate found no room for kind cargo"),
        "{said:?}"
    );
    assert!(said[3].contains("HEAVY_GATE_WAIT=1"));

    // A 75 from a gate run directly is that run's own exit code, not a refusal.
    let (ran, said, code) = sequenced(&[0, 0, NO_ROOM, 0, 0], None);
    assert_eq!((ran, code), (3, NO_ROOM));
    assert_eq!(said.len(), 3);
}
