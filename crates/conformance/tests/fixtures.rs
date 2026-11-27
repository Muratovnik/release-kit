//! Controls for the fixtures cases of the native guard and its wrappers stand on: the
//! release packer, the mirror case, the Python-free PATH and the index and mode
//! expectations. Each shows its check can fail, not only that it passes.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use conformance::{Tools, Verdict, isolation, pack, run_case};

fn tools() -> Tools {
    Tools {
        stand_in_betterleaks: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-betterleaks")),
        stand_in_lychee: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-lychee")),
        stand_in_gh: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-gh")),
        stand_in_ssh: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-ssh")),
        case_command: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-case-command")),
        stand_in_git_cliff: PathBuf::from(env!("CARGO_BIN_EXE_stand-in-git-cliff")),
    }
}

fn stub() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_relkit-stub"))
}

const MIRROR_CASE: &str = "push-real-hook-fetches-the-relkit-under-test-from-the-release-mirror";

fn case_text(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("cases")
        .join(format!("{name}.toml"));
    std::fs::read_to_string(path).expect("the case")
}

/// Write `text` as a case file of its own and run it against `relkit`.
fn run_text(text: &str, relkit: &Path) -> Result<Verdict, String> {
    let directory = tempfile::tempdir().expect("a directory for the case");
    let path = directory.path().join("variant.toml");
    std::fs::write(&path, text).expect("the case file");
    run_case(&path, relkit, &tools())
}

#[test]
fn the_mirror_case_runs_the_packed_relkit_it_downloaded() {
    // The stub is not a relkit that prints a version, so the case misses on that alone:
    // the hook downloaded, checked, unpacked and ran the executable it was given.
    let outcome = run_text(&case_text(MIRROR_CASE), stub());

    let Ok(Verdict::Misses(problem)) = outcome else {
        panic!("the stub prints no release-kit version: {outcome:?}");
    };
    assert!(
        problem.contains("stderr: does not contain \"release-kit \""),
        "{problem}"
    );
    assert!(problem.contains("relkit audit: passed"), "{problem}");
    assert!(!problem.contains("exit code"), "{problem}");
    assert!(!problem.contains("main -> main\""), "{problem}");
}

#[test]
fn the_mirror_case_refuses_an_archive_whose_digest_or_size_is_not_the_pinned_one() {
    let text = case_text(MIRROR_CASE);
    for (from, to, message) in [
        (
            "ARCHIVE_SHA256 = \"${archive_sha256}\"",
            format!("ARCHIVE_SHA256 = \"{}\"", "0".repeat(64)),
            format!("the pin names {}", "0".repeat(64)),
        ),
        (
            "ARCHIVE_SIZE = \"${archive_size}\"",
            "ARCHIVE_SIZE = \"1\"".to_owned(),
            "bytes, the pin names 1".to_owned(),
        ),
    ] {
        assert!(text.contains(from), "{from}");
        let outcome = run_text(&text.replace(from, &to), stub());

        let Ok(Verdict::Misses(problem)) = outcome else {
            panic!("a wrong {from} must stop the push: {outcome:?}");
        };
        assert!(
            problem.contains("exit code: expected 0, got 1"),
            "{problem}"
        );
        assert!(problem.contains(&message), "{problem}");
        assert!(
            problem.contains("stderr: does not contain \"main -> main\""),
            "{problem}"
        );
    }
}

#[test]
fn the_packed_archives_are_read_by_the_systems_own_tools() {
    let directory = tempfile::tempdir().expect("directory");
    let expected = std::fs::read(stub()).expect("the stub");
    let mut targets = vec!["x86_64-unknown-linux-gnu"];
    if cfg!(windows) {
        targets.push("x86_64-pc-windows-msvc");
    }
    let packed: Vec<pack::Packed> = targets
        .iter()
        .map(|target| pack::pack(stub(), target, directory.path()).expect("packed"))
        .collect();
    pack::write_sums(directory.path(), &packed).expect("sums");

    let sums = std::fs::read_to_string(directory.path().join(pack::SUMS)).expect("sums");
    for archive in &packed {
        let bytes = std::fs::read(directory.path().join(&archive.file)).expect("archive");
        assert_eq!(archive.size, bytes.len() as u64);
        assert!(
            sums.contains(&format!("{} *{}\n", archive.sha256, archive.file)),
            "{sums}"
        );

        let unpacked = directory.path().join(format!("out-{}", archive.target));
        std::fs::create_dir(&unpacked).expect("output directory");
        let windows = archive.file.ends_with(".zip");
        let tar = if windows {
            PathBuf::from(std::env::var_os("SYSTEMROOT").expect("SYSTEMROOT"))
                .join("System32")
                .join("tar.exe")
        } else {
            PathBuf::from("tar")
        };
        let status = Command::new(tar)
            .arg(if windows { "-xf" } else { "-xzf" })
            .arg(Path::new("..").join(&archive.file))
            .current_dir(&unpacked)
            .status()
            .expect("tar");
        assert!(status.success(), "{} does not unpack", archive.file);
        let member = if windows {
            unpacked.join("relkit.exe")
        } else {
            unpacked
                .join(archive.file.trim_end_matches(".tar.gz"))
                .join("relkit")
        };
        assert_eq!(std::fs::read(&member).expect("the executable"), expected);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&member)
                .expect("member")
                .permissions()
                .mode();
            assert_eq!(mode & 0o111, 0o111, "the executable bit survives");
        }
    }
    assert_eq!(sums.lines().count(), packed.len());
}

fn environment_with(path: OsString) -> Vec<(OsString, OsString)> {
    let mut environment: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    isolation::with_path(&mut environment, path);
    environment
}

#[test]
fn the_python_free_path_finds_git_and_no_python_and_the_check_catches_one() {
    let directory = tempfile::tempdir().expect("directory");
    let base = dunce::canonicalize(directory.path()).expect("canonical");
    let path = isolation::python_free_path(&base).expect("a PATH");

    assert!(isolation::find("git", &path).is_some(), "{path:?}");
    isolation::assert_without_python(&environment_with(path.clone())).expect("no Python");

    // The same PATH with a Python in front of it is refused by name.
    let planted = base.join("planted");
    std::fs::create_dir(&planted).expect("directory");
    let python = planted.join(if cfg!(windows) {
        "python3.exe"
    } else {
        "python3"
    });
    std::fs::write(&python, b"#!/bin/sh\nexit 0\n").expect("a python");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&python, std::fs::Permissions::from_mode(0o755)).expect("mode");
    }
    let mut directories = vec![planted];
    directories.extend(std::env::split_paths(&path));
    let with_python = std::env::join_paths(directories).expect("joined");
    let refused = isolation::assert_without_python(&environment_with(with_python))
        .expect_err("a Python on the PATH");
    assert!(refused.contains("finds a Python"), "{refused}");
    assert!(refused.contains("python3"), "{refused}");
}

const INDEX_CASE: &str = "description = \"index and mode expectations\"\n\
     [[fixture.commits]]\nmessage = \"docs: start\"\n\
     [fixture.commits.files]\n\"README.md\" = \"# Example\\n\"\n\
     [fixture.staged.files]\n\"tool/run\" = \"#!/bin/sh\\n\"\n\
     [run]\nargs = [\"audit\"]\n\
     [expect]\nexit = 0\n";

#[test]
fn index_staged_and_mode_expectations_hold_and_name_each_difference() {
    let holds = format!(
        "{INDEX_CASE}staged = [\"tool/run\"]\n\
         [expect.index]\n\"README.md\" = \"100644\"\n\"tool/run\" = \"100644\"\n\
         [expect.modes]\n\"README.md\" = \"644\"\n"
    );
    let outcome = run_text(&holds, stub());
    assert_eq!(outcome, Ok(Verdict::Meets));

    let differs = format!(
        "{INDEX_CASE}staged = [\"README.md\"]\n\
         [expect.index]\n\"tool/run\" = \"100755\"\n\"missing\" = \"100644\"\n\
         [expect.modes]\n\"README.md\" = \"755\"\n\"absent.sh\" = \"755\"\n"
    );
    let Ok(Verdict::Misses(problem)) = run_text(&differs, stub()) else {
        panic!("each wrong expectation must be named");
    };
    assert!(
        problem.contains("index tool/run: expected mode 100755, got 100644"),
        "{problem}"
    );
    assert!(
        problem.contains("index missing: not in the index"),
        "{problem}"
    );
    assert!(
        problem.contains("staged: expected [\"README.md\"], got [\"tool/run\"]"),
        "{problem}"
    );
    assert!(
        problem.contains("mode absent.sh: cannot be read"),
        "{problem}"
    );
    if cfg!(unix) {
        assert!(
            problem.contains("mode README.md: expected 755, got 644"),
            "{problem}"
        );
    }
}
