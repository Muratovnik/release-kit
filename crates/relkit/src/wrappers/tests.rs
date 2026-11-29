use super::*;

use std::process::Command;

fn digest(character: char) -> String {
    character.to_string().repeat(64)
}

fn pin_naming(targets: &[&str]) -> Pin {
    let mut text = String::from("format 1\nversion 1.0.0\nurl https://example.invalid/download\n");
    for (index, target) in targets.iter().enumerate() {
        let extension = if target.contains("-windows-") {
            "zip"
        } else {
            "tar.gz"
        };
        text.push_str(&format!(
            "asset {target} relkit-{target}.{extension} {} {}\n",
            index + 1,
            digest(char::from(b'a' + index as u8))
        ));
    }
    pin::parse(text.as_bytes()).expect("a valid pin")
}

fn host(system: System, arm64: bool, musl: bool) -> Host {
    Host {
        system,
        arm64,
        musl,
    }
}

#[test]
fn the_wrappers_are_ascii_with_lf_line_ends() {
    for wrapper in ALL {
        let bytes = wrapper.text.as_bytes();
        assert!(
            bytes.is_ascii(),
            "{} has a byte that is not ASCII",
            wrapper.path
        );
        assert!(
            !bytes.contains(&b'\r'),
            "{} has a carriage return",
            wrapper.path
        );
        assert!(
            bytes.ends_with(b"\n"),
            "{} does not end with LF",
            wrapper.path
        );
        let control = bytes
            .iter()
            .find(|byte| byte.is_ascii_control() && !matches!(byte, b'\n' | b'\t'));
        assert_eq!(control, None, "{} has a control character", wrapper.path);
    }
    assert!(SH.starts_with("#!/bin/sh\n"));
    // Windows PowerShell 5.1 would read a byte order mark as text of the first line.
    assert!(!PS1.starts_with('\u{feff}'));
}

#[test]
fn the_wrappers_are_the_files_of_this_crate() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/wrappers");
    assert_eq!(
        std::fs::read_to_string(directory.join("relkit.sh")).unwrap(),
        SH
    );
    assert_eq!(
        std::fs::read_to_string(directory.join("relkit.ps1")).unwrap(),
        PS1
    );
    assert_eq!(SH_WRAPPER.mode(), "100755");
    assert_eq!(PS1_WRAPPER.mode(), "100644");
}

#[test]
fn the_wrappers_look_for_musl_where_the_suite_can_move_the_loader() {
    // The wrapper suite runs a copy with this one literal moved into its fixture to
    // stand for a musl system, so each wrapper must hold it exactly once.
    for wrapper in ALL {
        assert_eq!(
            wrapper.text.matches("/lib/ld-musl-").count(),
            1,
            "{}",
            wrapper.path
        );
    }
}

#[test]
fn the_attribute_lines_are_appended_once_and_last() {
    let fresh = with_attributes("").expect("an edit");
    assert_eq!(
        fresh,
        "/.github/relkit text eol=lf\n/.github/relkit.ps1 text eol=lf\n/.github/relkit.pin text eol=lf\n"
    );
    assert_eq!(with_attributes(&fresh), None);

    let existing = "*.png binary\n* text=auto";
    let edited = with_attributes(existing).expect("an edit");
    assert_eq!(edited, format!("*.png binary\n* text=auto\n{fresh}"));
    assert_eq!(with_attributes(&edited), None);

    // A line after them could override them, so they move to the end again, once.
    let overridden = format!("{fresh}* -text\n");
    let moved = with_attributes(&overridden).expect("an edit");
    assert_eq!(moved, format!("* -text\n{fresh}"));
    assert_eq!(moved.matches("/.github/relkit text eol=lf").count(), 1);
    assert_eq!(with_attributes(&moved), None);

    // Blank lines after them change nothing that Git reads.
    assert_eq!(with_attributes(&format!("{fresh}\n\n")), None);
}

#[test]
fn a_crlf_attributes_file_gets_its_new_lines_with_crlf() {
    let edited = with_attributes("* text=auto\r\n").expect("an edit");
    assert_eq!(
        edited,
        "* text=auto\r\n/.github/relkit text eol=lf\r\n/.github/relkit.ps1 text eol=lf\r\n/.github/relkit.pin text eol=lf\r\n"
    );
    assert_eq!(with_attributes(&edited), None);
}

#[test]
fn check_attr_output_is_read_path_by_path() {
    let paths = attributed_paths();
    let good: String = paths
        .iter()
        .map(|path| format!("{path}: text: set\n{path}: eol: lf\n"))
        .collect();
    assert!(attribute_problems(&good, &paths).is_empty());

    let bad = good.replace(
        ".github/relkit.ps1: eol: lf",
        ".github/relkit.ps1: eol: crlf",
    );
    assert_eq!(
        attribute_problems(&bad, &paths),
        [".github/relkit.ps1 has eol crlf"]
    );
    let missing = good.replace(".github/relkit.pin: text: set\n", "");
    assert_eq!(
        attribute_problems(&missing, &paths),
        ["Git did not report text for .github/relkit.pin"]
    );
}

fn git(root: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .args(arguments)
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", root.join("no-global-config"))
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {arguments:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("UTF-8")
}

#[test]
fn a_tree_gets_the_wrappers_lf_attributes_and_the_executable_mode_in_the_index() {
    let directory = tempfile::tempdir().expect("a directory");
    let root = directory.path();
    git(root, &["init", "-q"]);
    // As Git for Windows sets it: the mode exists only in the index.
    git(root, &["config", "core.fileMode", "false"]);
    git(root, &["config", "core.autocrlf", "true"]);
    std::fs::write(root.join(".gitattributes"), "* text=auto\n").unwrap();

    let written = write_tree(root).expect("written");
    assert_eq!(
        written,
        [".github/relkit", ".github/relkit.ps1", ".gitattributes"]
    );
    assert_eq!(
        std::fs::read(root.join(".github/relkit")).unwrap(),
        SH.as_bytes()
    );
    assert_eq!(
        std::fs::read(root.join(".github/relkit.ps1")).unwrap(),
        PS1.as_bytes()
    );
    let cancel = Cancel::new();
    stage(root, &cancel).expect("staged");
    check_attributes(root, &cancel).expect("the attributes hold");

    let index = git(root, &["ls-files", "-s", "--", ".github", ".gitattributes"]);
    let modes: Vec<(&str, &str)> = index
        .lines()
        .map(|line| {
            let (meta, path) = line.split_once('\t').expect("a path");
            (meta.split(' ').next().expect("a mode"), path)
        })
        .collect();
    assert_eq!(
        modes,
        [
            ("100644", ".gitattributes"),
            ("100755", ".github/relkit"),
            ("100644", ".github/relkit.ps1"),
        ]
    );
    // A second run finds nothing to change in the attributes.
    assert_eq!(
        write_tree(root).expect("written"),
        [".github/relkit", ".github/relkit.ps1"]
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(root.join(".github/relkit"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
    }
}

#[test]
fn a_later_attributes_line_that_overrides_eol_is_refused_by_path() {
    let directory = tempfile::tempdir().expect("a directory");
    let root = directory.path();
    git(root, &["init", "-q"]);
    write_tree(root).expect("written");
    std::fs::create_dir_all(root.join(".github")).unwrap();
    std::fs::write(root.join(".github/.gitattributes"), "relkit.ps1 eol=crlf\n").unwrap();

    let Err(Fault::Failed(problem)) = check_attributes(root, &Cancel::new()) else {
        panic!("a nested attributes file overrides the line");
    };
    assert!(
        problem.contains(".github/relkit.ps1 has eol crlf"),
        "{problem}"
    );
    assert!(!problem.contains(".github/relkit has"), "{problem}");
}

#[test]
fn a_host_runs_its_own_build_and_musl_runs_only_a_musl_build() {
    let pin = pin_naming(&[
        "x86_64-unknown-linux-gnu",
        "aarch64-unknown-linux-gnu",
        "x86_64-apple-darwin",
    ]);
    let chosen = |host: Host| select(&pin, &host).map(|asset| asset.target.clone());

    assert_eq!(
        chosen(host(System::Linux, false, false)).unwrap(),
        "x86_64-unknown-linux-gnu"
    );
    assert_eq!(
        chosen(host(System::Linux, true, false)).unwrap(),
        "aarch64-unknown-linux-gnu"
    );
    assert_eq!(
        chosen(host(System::MacOs, false, false)).unwrap(),
        "x86_64-apple-darwin"
    );
    // A glibc build fails on musl in a way that names neither: the refusal names the
    // build that is missing.
    assert_eq!(
        chosen(host(System::Linux, false, true)).unwrap_err(),
        "no build for x86_64-unknown-linux-musl is pinned in .github/relkit.pin"
    );
    let musl = pin_naming(&["x86_64-unknown-linux-gnu", "x86_64-unknown-linux-musl"]);
    assert_eq!(
        select(&musl, &host(System::Linux, false, true))
            .unwrap()
            .target,
        "x86_64-unknown-linux-musl"
    );
    assert_eq!(
        chosen(host(System::MacOs, true, false)).unwrap_err(),
        "no build for aarch64-apple-darwin is pinned in .github/relkit.pin"
    );
}

#[test]
fn windows_on_arm_runs_the_arm_build_only_when_the_pin_names_it() {
    let both = pin_naming(&["x86_64-pc-windows-msvc", "aarch64-pc-windows-msvc"]);
    let x64 = pin_naming(&["x86_64-pc-windows-msvc"]);
    let arm = host(System::Windows, true, false);
    let intel = host(System::Windows, false, false);

    assert_eq!(
        select(&both, &arm).unwrap().target,
        "aarch64-pc-windows-msvc"
    );
    assert_eq!(select(&x64, &arm).unwrap().target, "x86_64-pc-windows-msvc");
    assert_eq!(
        select(&both, &intel).unwrap().target,
        "x86_64-pc-windows-msvc"
    );
    let none = pin_naming(&["x86_64-unknown-linux-gnu"]);
    assert_eq!(
        select(&none, &arm).unwrap_err(),
        "no build for aarch64-pc-windows-msvc is pinned in .github/relkit.pin"
    );
}

#[test]
fn this_host_is_read_as_the_wrappers_read_it() {
    let current = Host::current();
    if cfg!(windows) {
        assert_eq!(current.system, System::Windows);
        let arm = ["PROCESSOR_ARCHITECTURE", "PROCESSOR_ARCHITEW6432"]
            .iter()
            .any(|name| std::env::var(name).as_deref() == Ok("ARM64"));
        assert_eq!(current.arm64, arm || cfg!(target_arch = "aarch64"));
        assert!(!current.musl);
    } else if cfg!(target_os = "linux") {
        assert_eq!(current.system, System::Linux);
        assert_eq!(current.musl, cfg!(target_env = "musl"));
    }
}

#[test]
fn every_target_a_host_chooses_is_one_of_the_known_targets() {
    let mut chosen = Vec::new();
    for system in [System::Linux, System::MacOs, System::Windows] {
        for arm64 in [false, true] {
            for musl in [false, true] {
                let (target, fallback) = host(system, arm64, musl).targets();
                chosen.push(target);
                chosen.extend(fallback.map(str::to_owned));
            }
        }
    }
    for target in &chosen {
        assert!(TARGETS.contains(&target.as_str()), "{target}");
    }
    for target in TARGETS {
        assert!(chosen.iter().any(|chosen| chosen == target), "{target}");
    }
}
