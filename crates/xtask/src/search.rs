//! Finding a program the way the operating system would start it.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

/// The file `name` names in the first directory of `path` that has it, as
/// `shutil.which` finds it: on Windows also `name` with each extension `PATHEXT` lists.
pub fn on_path(name: &str, path: Option<&OsStr>) -> Option<PathBuf> {
    let path = path?;
    let candidates = candidates(name, std::env::var_os("PATHEXT").as_deref());
    std::env::split_paths(path)
        .filter(|directory| !directory.as_os_str().to_string_lossy().trim().is_empty())
        .find_map(|directory| {
            candidates
                .iter()
                .map(|candidate| directory.join(candidate))
                .find(|file| file.is_file())
        })
}

/// Whether this system could start `program` with `path` as its PATH: a path names an
/// existing file, a bare name is found on `path`. A program of another system, such as
/// `C:\Python\python.exe` read on Linux or `/usr/bin/python3` read on Windows, cannot.
pub fn runnable(program: &str, path: Option<&OsStr>) -> bool {
    let named = Path::new(program);
    if named.is_absolute() || named.components().count() > 1 {
        return named.is_file();
    }
    on_path(program, path).is_some()
}

/// The file names `name` may have on this system.
fn candidates(name: &str, pathext: Option<&OsStr>) -> Vec<OsString> {
    let mut names = vec![OsString::from(name)];
    if cfg!(windows) && Path::new(name).extension().is_none() {
        let extensions = pathext
            .map(|value| value.to_string_lossy().into_owned())
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".to_owned());
        names.extend(
            extensions
                .split(';')
                .filter(|extension| !extension.is_empty())
                .map(|extension| OsString::from(format!("{name}{extension}"))),
        );
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path_of(directories: &[&Path]) -> OsString {
        std::env::join_paths(directories).expect("a PATH")
    }

    #[test]
    fn a_name_is_found_in_the_first_directory_that_has_it() {
        let first = tempfile::tempdir().expect("a directory");
        let second = tempfile::tempdir().expect("a directory");
        let file = if cfg!(windows) { "tool.exe" } else { "tool" };
        std::fs::write(second.path().join(file), b"").expect("a tool");
        let path = path_of(&[first.path(), second.path()]);

        // Windows names a file in any case; PATHEXT's spelling of the extension finds it.
        let found = |path: &OsStr| {
            on_path("tool", Some(path)).map(|found| found.to_string_lossy().to_lowercase())
        };
        let expected = Some(second.path().join(file).to_string_lossy().to_lowercase());
        assert_eq!(found(&path), expected);
        assert_eq!(on_path("other", Some(&path)), None);
        assert_eq!(on_path("tool", None), None);
        // A directory of that name is not a program.
        std::fs::create_dir(first.path().join(file)).expect("a directory");
        assert_eq!(found(&path), expected);
    }

    #[test]
    fn another_systems_program_is_not_runnable() {
        let directory = tempfile::tempdir().expect("a directory");
        let program = directory.path().join("gate");
        std::fs::write(&program, b"").expect("a program");
        let path = path_of(&[directory.path()]);

        assert!(runnable(&program.to_string_lossy(), None));
        assert!(runnable("gate", Some(&path)));
        let foreign = if cfg!(windows) {
            "/usr/bin/python3"
        } else {
            r"C:\Python315\python.exe"
        };
        assert!(!runnable(foreign, Some(&path)));
        assert!(!runnable(
            &directory.path().join("missing").to_string_lossy(),
            Some(&path)
        ));
    }

    #[test]
    fn windows_names_take_each_pathext_extension() {
        let names = candidates("cargo", Some(OsStr::new(".EXE;.CMD")));
        if cfg!(windows) {
            assert_eq!(names, ["cargo", "cargo.EXE", "cargo.CMD"]);
            assert_eq!(candidates("cargo.exe", None), ["cargo.exe"]);
        } else {
            assert_eq!(names, ["cargo"]);
        }
    }
}
